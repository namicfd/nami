//! GitHub's REST API through curl, the bearer on curl's stdin so that no other process can read
//! it from the process list.

use std::fmt;
use std::io::{self, Write};
use std::process::{Command, Output, Stdio};

/// One call of GitHub's REST API. Its debug output leaves the bearer out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Call<'call> {
    /// The HTTP method, `GET` or `POST`.
    pub method: &'call str,
    /// The whole URL.
    pub url: &'call str,
    /// The JWT that authorizes the call.
    pub bearer: &'call str,
    /// The request's JSON body, if any.
    pub body: Option<&'call str>,
}

impl fmt::Debug for Call<'_> {
    /// Leaves the bearer out, so that no debug output prints the JWT.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Call")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("body", &self.body)
            .finish_non_exhaustive()
    }
}

/// What answers GitHub's API calls: curl for real, a fake in the tests.
pub trait Github: fmt::Debug {
    /// Makes `call`, and returns the body of a successful answer.
    ///
    /// # Errors
    ///
    /// The body of an unsuccessful answer, or what kept the call from being made.
    fn call(&mut self, call: &Call<'_>) -> Result<String, String>;
}

/// GitHub's API through the `curl` on `PATH`. Its own errors, such as a failed connection, go to
/// stderr.
#[derive(Debug, Clone, Copy, Default)]
pub struct Curl;

impl Github for Curl {
    fn call(&mut self, call: &Call<'_>) -> Result<String, String> {
        assert!(call.url.starts_with("https://"), "GitHub's API is called over HTTPS");
        let mut child = Command::new("curl")
            .args(curl_arguments(call))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| format!("curl does not start: {error}"))?;
        let mut stdin = child.stdin.take().expect("curl's stdin is piped, above");
        let written = stdin.write_all(authorization(call.bearer).as_bytes());
        drop(stdin);
        answer(child.wait_with_output(), written)
    }
}

/// The result of a call from curl's `waited` output and from `written`, the result of writing
/// the bearer to curl's stdin: the body of a successful answer, else the body of the answer or
/// what kept the call from being made. A failed wait wins over a failed write.
fn answer(waited: io::Result<Output>, written: io::Result<()>) -> Result<String, String> {
    let output = waited.map_err(|error| format!("curl fails: {error}"))?;
    written.map_err(|error| format!("curl does not read the bearer: {error}"))?;
    let body = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() { Ok(body) } else { Err(body) }
}

/// The header line that carries `bearer`, which curl reads from its stdin (`--header @-`).
fn authorization(bearer: &str) -> String {
    assert!(!bearer.is_empty(), "a call has a bearer");
    assert!(!bearer.contains(['\r', '\n']), "a bearer is one line");
    format!("Authorization: Bearer {bearer}\n")
}

/// The arguments of curl for `call`: everything but the bearer.
fn curl_arguments(call: &Call<'_>) -> Vec<String> {
    let mut arguments: Vec<String> = [
        "--silent",
        "--show-error",
        "--fail-with-body",
        "--request",
        call.method,
        "--header",
        "@-",
        "--header",
        "Accept: application/vnd.github+json",
        "--header",
        "X-GitHub-Api-Version: 2022-11-28",
    ]
    .map(str::to_owned)
    .into();
    if let Some(body) = call.body {
        arguments.extend(["--data".to_owned(), body.to_owned()]);
    }
    arguments.push(call.url.to_owned());
    assert!(!arguments.iter().any(|argument| argument.contains(call.bearer)), "no bearer");
    arguments
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{ExitStatus, Output};

    use super::{Call, answer, authorization, curl_arguments};

    /// What curl's wait gives when curl exits with `code` after printing `stdout`.
    fn waited(code: i32, stdout: &str) -> Output {
        let status = ExitStatus::from_raw(code << 8);
        assert_eq!(status.code(), Some(code), "a raw wait status holds the exit code above 8 bits");
        Output { status, stdout: stdout.as_bytes().to_vec(), stderr: Vec::new() }
    }

    // Goal: a call's result is the body when curl succeeds and the body as the error when it
    // fails; a failed wait for curl, and a failed write of the bearer, are errors that say so,
    // and a failed wait wins over a failed write. The wait fails here by its `io::Error`, the
    // same on every platform.
    #[test]
    fn a_call_answers_from_the_wait_and_the_write() {
        assert_eq!(answer(Ok(waited(0, "token")), Ok(())), Ok("token".to_owned()), "success");
        assert_eq!(answer(Ok(waited(22, "body")), Ok(())), Err("body".to_owned()), "a failure");
        let wait = || Err(io::Error::other("no child"));
        let refused = answer(wait(), Ok(()));
        assert_eq!(refused, Err("curl fails: no child".to_owned()), "a failed wait");
        let deaf = || Err(io::Error::other("broken pipe"));
        let unread = answer(Ok(waited(0, "token")), deaf());
        assert_eq!(unread, Err("curl does not read the bearer: broken pipe".to_owned()));
        let both = answer(wait(), deaf());
        assert_eq!(both, Err("curl fails: no child".to_owned()), "the wait wins");
    }

    // Goal: the bearer reaches curl only through stdin, never its arguments, which other
    // processes can read; the body and the URL are arguments.
    #[test]
    fn the_bearer_goes_through_stdin() {
        let call = Call {
            method: "POST",
            url: "https://api.github.com/app/installations/7/access_tokens",
            bearer: "header.payload.signature",
            body: Some(r#"{"repositories":["name"]}"#),
        };
        let arguments = curl_arguments(&call);
        assert!(!format!("{call:?}").contains("signature"), "no bearer in debug output");
        assert!(!arguments.iter().any(|argument| argument.contains("signature")));
        let tail = ["--data", r#"{"repositories":["name"]}"#, call.url];
        assert!(arguments.ends_with(&tail.map(str::to_owned)), "{arguments:?}");
        assert!(arguments.windows(2).any(|pair| pair == ["--header", "@-"]), "{arguments:?}");
        assert!(arguments.windows(2).any(|pair| pair == ["--request", "POST"]), "{arguments:?}");
        assert_eq!(authorization(call.bearer), "Authorization: Bearer header.payload.signature\n");
        let get = Call { method: "GET", body: None, ..call };
        assert!(!curl_arguments(&get).contains(&"--data".to_owned()), "a GET has no body");
    }

    // Goal: curl's command line is pinned whole, so that no flag or header changes unseen, and
    // a call's debug output names its method, URL and body, and nothing else.
    #[test]
    fn curl_runs_with_its_whole_command_line() {
        let url = "https://api.github.com/app/installations";
        let call = Call { method: "POST", url, bearer: "the.jwt", body: Some("{}") };
        let expected = [
            "--silent",
            "--show-error",
            "--fail-with-body",
            "--request",
            "POST",
            "--header",
            "@-",
            "--header",
            "Accept: application/vnd.github+json",
            "--header",
            "X-GitHub-Api-Version: 2022-11-28",
            "--data",
            "{}",
            url,
        ];
        assert_eq!(curl_arguments(&call), expected);
        let debug = format!(r#"Call {{ method: "POST", url: "{url}", body: Some("{{}}"), .. }}"#);
        assert_eq!(format!("{call:?}"), debug, "the bearer is left out");
    }
}
