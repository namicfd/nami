//! Acts as one of nami's GitHub Apps and mints short-lived tokens for it (ADR-20261206-1451):
//! - `nami-agent` (the default): agents push, open PRs and comment as `nami-agent[bot]`, never as
//!   the maintainer (ADR-0008). Code-owner review only works if the author of a PR is not the code
//!   owner.
//! - `nami-ci` (`NAMI_AGENT_APP=ci`): CI jobs file the issues that agents act on as `nami-ci[bot]`
//!   (ADR-0023). It never reads the agents' key or falls back to it, and `env` refuses it: its jobs
//!   mint one token and use it, and make no commits as the agents.
//! - `nami-reviewer` (`NAMI_AGENT_APP=reviewer`): the CI-hosted review posts, resolves its own
//!   threads and approves a PR's head as `nami-reviewer[bot]` (ADR-0023). Like `nami-ci`, it has no
//!   key on the agents' machines and no default key path, and never falls back.
//!
//! `nami-ci` and `nami-reviewer` are the CI apps. In CI (`CI` or `GITHUB_ACTIONS` is `true`),
//! only a CI app may act: the agents' key never reaches CI. In CI and for the CI apps, every
//! token is narrowed and `jwt` is refused.
//!
//! Usage, from the checkout (`cargo run --quiet --locked --package agent-token -- <command>`):
//! - `token` (the default): print an installation token, valid for an hour;
//! - `env`: print shell exports that make git and gh act as the bot;
//! - `git-credential get`: the git credential helper, which `env` and `.claude/settings.json`
//!   install;
//! - `jwt`: print the app's own JWT, valid for nine minutes; not in CI or for the CI apps;
//! - `request`: print the token request's body; asks GitHub nothing.
//!
//! Agents call it as `GH_TOKEN=$(cargo run --quiet --locked --package agent-token) gh ...`.
//! stdout holds only what the command prints; a refusal goes to stderr, prefixed with
//! `agent-token: `, with a non-zero exit, and prints nothing on stdout.
//!
//! After `eval "$(cargo run --quiet --locked --package agent-token -- env)"`, every git and gh
//! command in that shell and its children acts as the bot:
//! - commits are authored and committed by `nami-agent[bot]`;
//! - git fetches and pushes over HTTPS with a fresh token each time, also for `git@github.com:`
//!   remotes, through the credential helper;
//! - git never prompts for a password, so a missing key fails at once;
//! - git never replays a recorded rerere resolution, which the shared `.git/rr-cache` would
//!   otherwise turn on;
//! - gh uses `GH_TOKEN`, which expires after an hour. Run `env` again for longer sessions.
//!
//! Configuration, from the environment:
//! - `NAMI_AGENT_APP`: which app to act as: `agent` (default), `ci` or `reviewer`;
//! - `NAMI_AGENT_KEY`: the agents' app's private key (default `~/.config/nami/nami-agent.pem`);
//! - `NAMI_AGENT_CLIENT_ID`: the agents' app's client ID (default: nami-agent's);
//! - `NAMI_CI_KEY`, `NAMI_CI_CLIENT_ID`: the CI app's key file and client ID (no defaults: CI
//!   writes the key to a file, and the ID is a repository variable);
//! - `NAMI_REVIEWER_KEY`, `NAMI_REVIEWER_CLIENT_ID`: the same for the reviewer app;
//! - `NAMI_AGENT_REPO`: owner/name of the repository (default `namicfd/nami`);
//! - `NAMI_AGENT_PERMISSIONS`: a JSON object that narrows the token to fewer permissions than the
//!   app has, such as `{"issues":"write"}`. Unset or empty, the token has all of the app's
//!   permissions. That is refused in CI and for the CI apps anywhere (ADR-0023, rule 2). `{}`
//!   narrows nothing and is always refused.
//!
//! An empty variable counts as unset. Needs curl.

mod github;
pub mod json;
mod jwt;

use std::ffi::OsString;
use std::io::BufRead;
use std::path::PathBuf;
use std::{fmt, fs};

pub use github::{Call, Curl, Github};

/// GitHub's REST API.
const API: &str = "https://api.github.com";

/// The agents' app's client ID, which is public.
const AGENT_CLIENT_ID: &str = "Iv23liAQwForBGxIuQZv";

/// The repository the tokens are for, unless `NAMI_AGENT_REPO` names another.
const REPOSITORY: &str = "namicfd/nami";

/// The bot's name in commits.
const BOT_NAME: &str = "nami-agent[bot]";

/// The bot's e-mail in commits. Its user ID (not the app ID) comes from
/// `gh api 'users/nami-agent%5Bbot%5D' --jq .id`.
const BOT_EMAIL: &str = "360897210+nami-agent[bot]@users.noreply.github.com";

/// The git credential helper: this crate's `git-credential`, in the checkout that git works in.
/// `.claude/settings.json` sets the same value, and a test holds them equal.
const HELPER: &str = "!cargo run --quiet --locked --manifest-path \
                      \"$(git rev-parse --show-toplevel)/Cargo.toml\" --package agent-token -- \
                      git-credential";

/// How many lines of git's credential request are read, its end included; git sends a handful.
const REQUEST_LINES_MAX: u32 = 64;

/// The refusal of a value of `NAMI_AGENT_PERMISSIONS` that is not a JSON object.
const NOT_AN_OBJECT: &str =
    "NAMI_AGENT_PERMISSIONS must be a JSON object, such as '{\"issues\":\"write\"}'";

/// Looks up an environment variable; `None` when it is unset.
pub type Variable<'lookup> = &'lookup dyn Fn(&str) -> Option<OsString>;

/// One of nami's GitHub Apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum App {
    /// `nami-agent`, the agents' app.
    Agent,
    /// `nami-ci`, which files the issues of continuous integration.
    Integration,
    /// `nami-reviewer`, the CI-hosted review.
    Reviewer,
}

impl App {
    /// The app's name in `NAMI_AGENT_APP` and in messages.
    const fn name(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Integration => "ci",
            Self::Reviewer => "reviewer",
        }
    }
}

/// Who acts, and for what, as the environment says.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
    /// The app that acts.
    app: App,
    /// The file with the app's private key; `None` for the agents' app when neither
    /// `NAMI_AGENT_KEY` nor `HOME` is set.
    key: Option<PathBuf>,
    /// The app's client ID, the JWT's issuer.
    client_id: String,
    /// The repository, `owner/name`.
    repository: String,
    /// `NAMI_AGENT_PERMISSIONS`, empty when unset.
    permissions: String,
    /// Whether the token must be narrowed and no JWT printed: in CI, and for the CI apps.
    must_narrow: bool,
}

/// Runs the command in `arguments` with the environment that `variable` looks up, git's
/// credential request on `input`, and GitHub behind `github`.
///
/// # Errors
///
/// The refusal, which the binary prints on stderr after `agent-token: `.
pub fn run(
    arguments: &[String],
    variable: Variable<'_>,
    input: &mut dyn BufRead,
    github: &mut dyn Github,
) -> Result<String, String> {
    let identity = identity(variable)?;
    let command = arguments.first().map_or("", String::as_str);
    let output = match command {
        "" | "token" => token(&identity, github)? + "\n",
        "env" => env_exports(&identity, github)?,
        "git-credential" => {
            // Without an action, as with any action but `get`, the helper answers nothing:
            // #[gamma::skip(literal.str_to_xyzzy, reason = "any text but `get` answers nothing")]
            let action = arguments.get(1).map_or("", String::as_str);
            git_credential(&identity, action, input, github)?
        }
        "jwt" => {
            if identity.must_narrow {
                return Err("'jwt' is refused in CI and for the CI apps: a JWT can mint a token \
                            with every permission of the app (ADR-0023, rule 2); use 'token' \
                            with NAMI_AGENT_PERMISSIONS"
                    .to_owned());
            }
            app_jwt(&identity, jwt::now)? + "\n"
        }
        "request" => token_request(&identity)? + "\n",
        other => {
            return Err(format!(
                "unknown command '{other}'; use token, env, git-credential, jwt or request"
            ));
        }
    };
    assert!(!output.is_empty() || command == "git-credential", "only a helper prints nothing");
    Ok(output)
}

/// The value of the variable `name`, or `None` when it is unset or empty.
fn value(variable: Variable<'_>, name: &str) -> Option<OsString> {
    let found = variable(name).filter(|value| !value.is_empty());
    assert!(!name.is_empty(), "a variable has a name");
    found
}

/// The text of the variable `name`, empty when it is unset.
fn text(variable: Variable<'_>, name: &str) -> String {
    let found = value(variable, name).map(|value| value.to_string_lossy().into_owned());
    found.unwrap_or_default()
}

/// Who acts, from the environment.
fn identity(variable: Variable<'_>) -> Result<Identity, String> {
    // Reading a variable changes nothing, so the order of the two reads does not matter:
    // #[gamma::skip(collection.reverse_array, reason = "the reads commute")]
    let in_ci = ["CI", "GITHUB_ACTIONS"].iter().any(|name| text(variable, name) == "true");
    let app = match text(variable, "NAMI_AGENT_APP").as_str() {
        "" | "agent" => App::Agent,
        "ci" => App::Integration,
        "reviewer" => App::Reviewer,
        other => {
            return Err(format!(
                "unknown app '{other}' in NAMI_AGENT_APP; use agent, ci or reviewer"
            ));
        }
    };
    if in_ci && app == App::Agent {
        return Err("the agents' app never acts in CI, and its key stays on the agents' \
                    machines (ADR-0023); a CI job uses NAMI_AGENT_APP=ci"
            .to_owned());
    }
    let (key, client_id) = match app {
        App::Agent => agent_settings(variable),
        App::Integration => ci_settings(variable, ["NAMI_CI_KEY", "NAMI_CI_CLIENT_ID"], "CI", 8)?,
        App::Reviewer => {
            ci_settings(variable, ["NAMI_REVIEWER_KEY", "NAMI_REVIEWER_CLIENT_ID"], "reviewer", 11)?
        }
    };
    let repository = Some(text(variable, "NAMI_AGENT_REPO")).filter(|name| !name.is_empty());
    let identity = Identity {
        app,
        key,
        client_id,
        repository: repository.unwrap_or_else(|| REPOSITORY.to_owned()),
        permissions: text(variable, "NAMI_AGENT_PERMISSIONS"),
        // Defence in depth: the agents' app is refused in CI above, so only a CI app, which
        // narrows anyway, gets here in CI; `in_ci` still narrows if that refusal ever goes.
        // #[gamma::skip(logical.or_remove_left, reason = "the agents' app is refused in CI")]
        must_narrow: in_ci || app != App::Agent,
    };
    assert!(!identity.client_id.is_empty(), "every app has a client ID");
    assert!(app == App::Agent || identity.key.is_some(), "a CI app has a key file");
    Ok(identity)
}

/// The agents' key file and client ID, which have defaults. The key file is `None` when neither
/// `NAMI_AGENT_KEY` nor `HOME` is set: only a command that signs needs it.
fn agent_settings(variable: Variable<'_>) -> (Option<PathBuf>, String) {
    let default =
        value(variable, "HOME").map(|home| PathBuf::from(home).join(".config/nami/nami-agent.pem"));
    let key = value(variable, "NAMI_AGENT_KEY").map(PathBuf::from).or(default);
    let client_id =
        Some(text(variable, "NAMI_AGENT_CLIENT_ID")).filter(|client| !client.is_empty());
    assert!(key.as_ref().is_none_or(|path| !path.as_os_str().is_empty()), "a key has a path");
    (key, client_id.unwrap_or_else(|| AGENT_CLIENT_ID.to_owned()))
}

/// A CI app's key file and client ID, from the variables `names`, which have no defaults:
/// `label` names the app in the refusal, and `step` the step of
/// `docs/operations/github-setup.md` that sets the client ID up.
fn ci_settings(
    variable: Variable<'_>,
    names: [&str; 2],
    label: &str,
    step: u32,
) -> Result<(Option<PathBuf>, String), String> {
    let [key_name, client_name] = names;
    let key = value(variable, key_name).ok_or_else(|| {
        format!("{key_name} is not set; it names the file with the {label} app's key")
    })?;
    let client_id = text(variable, client_name);
    if client_id.is_empty() {
        return Err(format!(
            "{client_name} is not set; see docs/operations/github-setup.md, step {step}"
        ));
    }
    Ok((Some(PathBuf::from(key)), client_id))
}

/// The app's JWT, signed with its private key and issued at the time that `clock` reads, in
/// seconds since 1970. The clock is read first, so that a test reaches its error without a key.
fn app_jwt(identity: &Identity, clock: fn() -> Result<u64, String>) -> Result<String, String> {
    let now = clock()?;
    let app = identity.app.name();
    let file = identity
        .key
        .as_ref()
        .ok_or("HOME is not set, so the agents' key has no default path; set NAMI_AGENT_KEY")?;
    let path = file.display();
    let pem = fs::read_to_string(file)
        .map_err(|_| format!("cannot read the {app} app's private key at {path}"))?;
    let key = jwt::private_key(&pem).ok_or_else(|| {
        format!("the {app} app's private key at {path} is no RSA key in PEM form")
    })?;
    let signed = jwt::sign(key, &identity.client_id, now);
    assert_eq!(signed.matches('.').count(), 2, "a JWT has three parts");
    Ok(signed)
}

/// The body of the token request: this one repository, and the permissions if any are named.
/// CI and the CI apps must name them, so that no job holds a token with all of an app's
/// permissions.
fn token_request(identity: &Identity) -> Result<String, String> {
    let repository = &identity.repository;
    let name = repository.split_once('/').map_or(repository.as_str(), |(_, name)| name);
    let repositories = format!(r#""repositories":[{}]"#, json::quote(name));
    if identity.permissions.is_empty() {
        if identity.must_narrow {
            return Err("CI and the CI apps must narrow the token: set NAMI_AGENT_PERMISSIONS \
                        to the permissions the job needs, such as '{\"issues\":\"write\"}' \
                        (ADR-0023, rule 2)"
                .to_owned());
        }
        return Ok(format!("{{{repositories}}}"));
    }
    let permissions = json::parse(&identity.permissions).map_err(|_| NOT_AN_OBJECT.to_owned())?;
    let members = permissions.members.ok_or_else(|| NOT_AN_OBJECT.to_owned())?;
    if members.is_empty() {
        return Err("NAMI_AGENT_PERMISSIONS is {}, which narrows nothing; name the permissions \
                    the token needs, such as '{\"issues\":\"write\"}'"
            .to_owned());
    }
    assert!(permissions.compact.starts_with('{'), "the permissions are an object");
    Ok(format!(r#"{{{repositories},"permissions":{}}}"#, permissions.compact))
}

/// GitHub's API, as the app whose JWT is `bearer`.
struct Api<'api> {
    /// What answers the calls.
    github: &'api mut dyn Github,
    /// The app's JWT.
    bearer: &'api str,
}

impl fmt::Debug for Api<'_> {
    /// Leaves the JWT out, so that no debug output prints it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Api").field("github", &self.github).finish_non_exhaustive()
    }
}

impl Api<'_> {
    /// Makes one call, `method` at `path` with `body`, and returns the body of the answer.
    fn call(&mut self, method: &str, path: &str, body: Option<&str>) -> Result<String, String> {
        assert!(path.starts_with('/'), "an API path is absolute");
        assert!(!self.bearer.is_empty(), "a call has a bearer");
        let url = format!("{API}{path}");
        let request = Call { method, url: &url, bearer: self.bearer, body };
        self.github.call(&request).map_err(|answer| {
            let parsed = json::parse(&answer).ok();
            let message = parsed.and_then(|document| document.string("message"));
            let detail = message.unwrap_or_else(|| answer.trim().to_owned());
            format!("GitHub API {method} {path} failed: {detail}")
        })
    }
}

/// An installation token, scoped to this one repository.
fn token(identity: &Identity, github: &mut dyn Github) -> Result<String, String> {
    let request = token_request(identity)?;
    let bearer = app_jwt(identity, jwt::now)?;
    let mut api = Api { github, bearer: &bearer };
    let lookup = format!("/repos/{}/installation", identity.repository);
    let installation = json::parse(&api.call("GET", &lookup, None)?).ok();
    let number = installation.as_ref().and_then(|answer| answer.member("id")).unwrap_or_default();
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("unexpected installation ID '{number}'"));
    }
    let mint = format!("/app/installations/{number}/access_tokens");
    let answer = api.call("POST", &mint, Some(&request))?;
    // The answer holds the token: no message quotes it.
    let minted = json::parse(&answer).ok().and_then(|document| document.string("token"));
    let token = minted.ok_or("GitHub's answer to the token request holds no token")?;
    // Printed single-quoted for a shell, and as a line for git: no quote, blank or control.
    let plain = |byte: u8| byte.is_ascii_graphic() && byte != b'\'' && byte != b'\\';
    if token.is_empty() || !token.bytes().all(plain) {
        return Err("GitHub's token is empty or holds a quote, a backslash, a blank or a control \
                    character"
            .to_owned());
    }
    Ok(token)
}

/// The git credential helper protocol: answer `get` for `https://github.com`, ignore the rest.
/// Tokens are minted on demand and never stored, so `store` and `erase` have nothing to do.
/// The token is minted, and its status checked, before anything is printed.
fn git_credential(
    identity: &Identity,
    action: &str,
    input: &mut dyn BufRead,
    github: &mut dyn Github,
) -> Result<String, String> {
    if identity.app != App::Agent {
        return Err("'git-credential' pushes as the agents, so it is for the agents' app only; \
                    a CI job mints one narrowed token with 'token' (ADR-0023, rule 2)"
            .to_owned());
    }
    if action != "get" {
        return Ok(String::new());
    }
    let (mut protocol, mut host) = (String::new(), String::new());
    let mut ended = false;
    for _ in 0..REQUEST_LINES_MAX {
        let mut read = String::new();
        let outcome = input.read_line(&mut read);
        let _bytes: usize =
            outcome.map_err(|error| format!("cannot read git's request: {error}"))?;
        // The request ends at a blank line or at the end of the input (git-credential(1)); git
        // itself sends no blank line. Like the shell's `read`, a last line without its newline
        // is not read.
        let Some(line) = read.strip_suffix('\n').filter(|line| !line.is_empty()) else {
            ended = true;
            break;
        };
        if let Some(value) = line.strip_prefix("protocol=") {
            value.clone_into(&mut protocol);
        } else if let Some(value) = line.strip_prefix("host=") {
            value.clone_into(&mut host);
        } else {
            // Git's other attributes, such as `path`, do not change the answer.
        }
    }
    if !ended {
        return Err(format!(
            "git's request does not end, with a blank line or the end of the input, within \
             its first {REQUEST_LINES_MAX} lines"
        ));
    }
    if protocol != "https" || host != "github.com" {
        return Ok(String::new());
    }
    let password = token(identity, github)?;
    assert!(!password.contains('\n'), "a token is one line");
    Ok(format!("username=x-access-token\npassword={password}\n"))
}

/// The variables, beyond `GH_TOKEN`, that make git act as the bot, in the order `env` exports
/// them. The empty `credential.helper` first clears the helpers from the user's own config (for
/// example osxkeychain), so the maintainer's credentials are never used.
const EXPORTS: [[(&str, &str); 2]; 6] = [
    [("GIT_AUTHOR_NAME", BOT_NAME), ("GIT_COMMITTER_NAME", BOT_NAME)],
    [("GIT_AUTHOR_EMAIL", BOT_EMAIL), ("GIT_COMMITTER_EMAIL", BOT_EMAIL)],
    [("GIT_TERMINAL_PROMPT", "0"), ("GIT_CONFIG_COUNT", "4")],
    [("GIT_CONFIG_KEY_0", "credential.helper"), ("GIT_CONFIG_VALUE_0", "")],
    [("GIT_CONFIG_KEY_1", "credential.helper"), ("GIT_CONFIG_VALUE_1", HELPER)],
    [
        ("GIT_CONFIG_KEY_2", "url.https://github.com/.insteadOf"),
        ("GIT_CONFIG_VALUE_2", "git@github.com:"),
    ],
];

/// The last configuration entry, which turns rerere off; `GIT_CONFIG_COUNT` counts it.
const RERERE: [(&str, &str); 2] =
    [("GIT_CONFIG_KEY_3", "rerere.enabled"), ("GIT_CONFIG_VALUE_3", "false")];

/// Exports for a shell whose git and gh act as the bot: `GH_TOKEN` and [`EXPORTS`], each
/// single-quoted, so the shell expands nothing in them.
fn env_exports(identity: &Identity, github: &mut dyn Github) -> Result<String, String> {
    if identity.app != App::Agent {
        return Err("'env' makes git commit as nami-agent[bot], so it is for the agents' app only"
            .to_owned());
    }
    let gh_token = token(identity, github)?;
    let mut lines = vec![format!("export GH_TOKEN='{gh_token}'")];
    for pair in EXPORTS.iter().chain([&RERERE]) {
        let quoted = pair.map(|(name, value)| {
            assert!(!value.contains('\''), "the single-quoted value of {name} holds no quote");
            format!("{name}='{value}'")
        });
        lines.push(format!("export {}", quoted.join(" ")));
    }
    assert_eq!(lines.len(), EXPORTS.len() + 2, "one line per pair, and the token's");
    Ok(lines.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::{AGENT_CLIENT_ID, Api, App, Identity, app_jwt};
    use crate::github::Curl;

    // Goal: a clock that cannot be read, such as one before 1970, refuses the JWT with its
    // error instead of signing one.
    #[test]
    fn a_clock_that_fails_refuses_the_jwt() {
        let identity = Identity {
            app: App::Agent,
            key: None,
            client_id: AGENT_CLIENT_ID.to_owned(),
            repository: "namicfd/nami".to_owned(),
            permissions: String::new(),
            must_narrow: false,
        };
        let before_1970 = || Err("the clock is before 1970; set the clock".to_owned());
        let refusal = "the clock is before 1970; set the clock".to_owned();
        assert_eq!(app_jwt(&identity, before_1970), Err(refusal));
    }

    // Goal: the API's debug output names what answers it, and leaves the JWT out.
    #[test]
    fn the_api_debug_output_leaves_the_jwt_out() {
        let mut curl = Curl;
        let api = Api { github: &mut curl, bearer: "the.jwt" };
        assert_eq!(format!("{api:?}"), "Api { github: Curl, .. }");
    }
}
