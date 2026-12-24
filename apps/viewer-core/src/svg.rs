//! The SVG writer, in plain Rust: a scene to SVG text (ADR-20261217-0004, point 5).
//!
//! The text is deterministic. It holds one element a line, in the scene's order. Every
//! coordinate and length is written in pixels with two decimals, such as `12.50`, rounded by
//! the standard library's exact decimal formatting, and a value that rounds to zero is written
//! `0.00`, never `-0.00`. Colours are written `#rrggbb`.
//!
//! A raster is an `image` element that holds the raster as a PNG, in base64, at one pixel per value
//! of the data. `image-rendering` asks the viewer of the SVG to scale it without smoothing.
//!
//! Text and font names are escaped for XML. One that holds a control character, or U+FFFE or
//! U+FFFF, is refused: XML 1.0 cannot hold those two, nor the controls below U+0020 but tab,
//! line feed and carriage return, and a scene's text is one line, which needs no control
//! character. SVG reads `font-family` as a CSS list of families, so a font's family is written
//! as one quoted CSS string, in which spaces, commas and quotes are part of the name, unless it
//! is one of the generic families that CSS writes as plain keywords, such as `sans-serif`.

use core::fmt::Write as _;
use std::io::Cursor;

use anyhow::{Context as _, Result, ensure};
use image::{ImageFormat, Rgba};

use crate::scene::{
    Anchor, Colour, Item, Markers, Polyline, Raster, Rectangle, Scene, Stroke, Text,
};

/// The 64 digits of base64, in the order of their values (RFC 4648, section 4).
const BASE64_DIGITS: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The generic font families that `font-family` takes as plain keywords: CSS Fonts Level 3's
/// five and Level 4's `system-ui`, `math` and four `ui-` families. A family of one of these
/// names is written unquoted, so that it names the generic family; any other name, such as
/// `emoji`, is quoted, and names a font of that name.
const GENERIC_FAMILIES: [&str; 11] = [
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "math",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
];

/// The SVG text of `scene`, ending in a newline.
///
/// # Errors
///
/// A text, or a font's family name, that holds a control character, U+FFFE or U+FFFF; or a raster
/// that `image` cannot encode as a PNG.
pub fn write(scene: &Scene) -> Result<String> {
    let size = scene.size;
    assert!(size.width > 0.0, "a scene has a positive width, got {size:?}");
    assert!(size.height > 0.0, "a scene has a positive height, got {size:?}");
    let width = number(size.width);
    let height = number(size.height);
    let mut svg = String::new();
    // #[gamma::skip(try.propagate_to_unwrap, reason = "a String takes any text")]
    write!(svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" "#)?;
    // #[gamma::skip(try.propagate_to_unwrap, reason = "a String takes any text")]
    writeln!(svg, r#"viewBox="0 0 {width} {height}">"#)?;
    for item in &scene.items {
        match item {
            // #[gamma::skip(try.propagate_to_unwrap, reason = "a String takes any text")]
            Item::Polyline(polyline) => write_polyline(&mut svg, polyline)?,
            // #[gamma::skip(try.propagate_to_unwrap, reason = "a String takes any text")]
            Item::Markers(markers) => write_markers(&mut svg, markers)?,
            // #[gamma::skip(try.propagate_to_unwrap, reason = "a String takes any text")]
            Item::Rectangle(rectangle) => write_rectangle(&mut svg, rectangle)?,
            // #[gamma::skip(try.propagate_to_unwrap, reason = "memory takes any PNG and text")]
            Item::Raster(raster) => write_raster(&mut svg, raster)?,
            Item::Text(text) => write_text(&mut svg, text)?,
        }
    }
    svg.push_str("</svg>\n");
    let elements: usize = scene
        .items
        .iter()
        .map(|item| match item {
            Item::Markers(markers) => markers.centres.len(),
            Item::Polyline(_) | Item::Rectangle(_) | Item::Raster(_) | Item::Text(_) => 1,
        })
        .sum();
    assert_eq!(svg.lines().count(), elements + 2, "one element a line, within the root's tags");
    Ok(svg)
}

/// Writes `polyline` as a `polyline` element, unfilled.
// #[gamma::skip(try.propagate_to_unwrap, reason = "a String takes any text")]
fn write_polyline(svg: &mut String, polyline: &Polyline) -> Result<()> {
    assert!(!polyline.points.is_empty(), "a polyline has at least one point");
    let mut points = String::new();
    for point in &polyline.points {
        if !points.is_empty() {
            points.push(' ');
        }
        write!(points, "{},{}", number(point.left), number(point.top))?;
    }
    assert!(!points.is_empty(), "a polyline's points are written");
    let stroke = stroke(polyline.stroke);
    writeln!(svg, r#"<polyline points="{points}" fill="none"{stroke}/>"#)?;
    Ok(())
}

/// Writes `markers` as a `circle` element for each centre.
// #[gamma::skip(try.propagate_to_unwrap, reason = "a String takes any text")]
fn write_markers(svg: &mut String, markers: &Markers) -> Result<()> {
    assert!(markers.radius > 0.0, "a marker has a positive radius, got {}", markers.radius);
    let radius = number(markers.radius);
    assert!(markers.radius.is_finite(), "a marker has a finite radius, got {}", markers.radius);
    let fill = colour(markers.fill);
    for centre in &markers.centres {
        let left = number(centre.left);
        let top = number(centre.top);
        writeln!(svg, r#"<circle cx="{left}" cy="{top}" r="{radius}" fill="{fill}"/>"#)?;
    }
    Ok(())
}

/// Writes `rectangle` as a `rect` element: `fill="none"` when it is not filled, and no stroke
/// when it has no outline.
// #[gamma::skip(try.propagate_to_unwrap, reason = "a String takes any text")]
fn write_rectangle(svg: &mut String, rectangle: &Rectangle) -> Result<()> {
    let area = rectangle.area;
    assert!(area.width >= 0.0, "a rectangle's width must not be negative, got {area:?}");
    assert!(area.height >= 0.0, "a rectangle's height must not be negative, got {area:?}");
    let (left, top) = (number(area.left), number(area.top));
    let (width, height) = (number(area.width), number(area.height));
    let fill = rectangle.fill.map_or_else(|| "none".to_owned(), colour);
    let stroke = rectangle.stroke.map_or_else(String::new, stroke);
    writeln!(
        svg,
        r#"<rect x="{left}" y="{top}" width="{width}" height="{height}" fill="{fill}"{stroke}/>"#
    )?;
    Ok(())
}

/// Writes `raster` as an `image` element that holds it as a PNG of the raster's own size,
/// stretched over its area without smoothing.
// #[gamma::skip(try.propagate_to_unwrap, reason = "memory takes any PNG and text")]
fn write_raster(svg: &mut String, raster: &Raster) -> Result<()> {
    let Raster { area, pixels } = raster;
    assert!(area.width >= 0.0, "a raster's width must not be negative, got {area:?}");
    assert!(area.height >= 0.0, "a raster's height must not be negative, got {area:?}");
    assert!(pixels.width() > 0, "a raster has at least one column");
    assert!(pixels.height() > 0, "a raster has at least one row");
    assert!(
        pixels.pixels().all(|pixel| matches!(pixel, Rgba([_, _, _, u8::MAX]))),
        "a raster's pixels are opaque"
    );
    let mut png = Cursor::new(Vec::new());
    // #[gamma::skip(literal, reason = "memory takes any PNG, so nothing reads the context")]
    pixels.write_to(&mut png, ImageFormat::Png).context("encode a raster as a PNG")?;
    let encoded = base64(png.get_ref());
    let (left, top) = (number(area.left), number(area.top));
    let (width, height) = (number(area.width), number(area.height));
    write!(svg, r#"<image x="{left}" y="{top}" width="{width}" height="{height}" "#)?;
    write!(svg, r#"preserveAspectRatio="none" image-rendering="pixelated" "#)?;
    writeln!(svg, r#"href="data:image/png;base64,{encoded}"/>"#)?;
    Ok(())
}

/// `bytes` in base64, padded with `=` to whole groups of four digits (RFC 4648, section 4).
fn base64(bytes: &[u8]) -> String {
    let mut text = String::new();
    for group in bytes.chunks(3) {
        // #[gamma::skip(literal.int_increment, reason = "a 1 sets none of the digits' bits")]
        let mut padded = [0; 4];
        for (place, byte) in padded.iter_mut().skip(1).zip(group) {
            *place = *byte;
        }
        let bits = u32::from_be_bytes(padded);
        // A group of n bytes fills n + 1 digits of six bits, the highest first.
        for shift in [18, 12, 6, 0].into_iter().take(group.len() + 1) {
            let digit = usize::try_from((bits >> shift) & 0x3F).expect("six bits fit in usize");
            let character = BASE64_DIGITS.get(digit).expect("six bits name one of 64 digits");
            text.push(char::from(*character));
        }
        for _ in group.len()..3 {
            text.push('=');
        }
    }
    assert_eq!(text.len(), bytes.len().div_ceil(3) * 4, "four digits for each three bytes");
    text
}

/// Writes `text` as a `text` element, its content escaped, and its font's family as one CSS
/// family, escaped.
fn write_text(svg: &mut String, text: &Text) -> Result<()> {
    let font = &text.font;
    assert!(font.size > 0.0, "a font has a positive size, got {}", font.size);
    let (left, top) = (number(text.position.left), number(text.position.top));
    let family = escaped(&css_family(&font.family))?;
    let size = number(font.size);
    let anchor = match text.anchor {
        Anchor::Start => "start",
        Anchor::Middle => "middle",
        Anchor::End => "end",
    };
    let fill = colour(text.colour);
    let content = escaped(&text.content)?;
    // #[gamma::skip(try.propagate_to_unwrap, reason = "a String takes any text")]
    write!(svg, r#"<text x="{left}" y="{top}" font-family="{family}" font-size="{size}" "#)?;
    // #[gamma::skip(try.propagate_to_unwrap, reason = "a String takes any text")]
    writeln!(svg, r#"text-anchor="{anchor}" fill="{fill}">{content}</text>"#)?;
    Ok(())
}

/// The attributes of `stroke`, each after a space.
fn stroke(stroke: Stroke) -> String {
    assert!(stroke.width > 0.0, "a stroke has a positive width, got {}", stroke.width);
    assert!(stroke.width.is_finite(), "a stroke has a finite width, got {}", stroke.width);
    format!(r#" stroke="{}" stroke-width="{}""#, colour(stroke.colour), number(stroke.width))
}

/// `colour` as `#rrggbb`, in lower case.
fn colour(colour: Colour) -> String {
    let text = format!("#{:02x}{:02x}{:02x}", colour.red, colour.green, colour.blue);
    assert!(text.starts_with('#'), "a colour starts with #, got {text}");
    assert_eq!(text.len(), 7, "a colour has six hex digits, got {text}");
    text
}

/// `value`, which must be finite, with two decimals: `0.00` for any value that rounds to zero.
fn number(value: f64) -> String {
    assert!(value.is_finite(), "a coordinate or length must be finite, got {value}");
    let text = format!("{value:.2}");
    let written = if text == "-0.00" { "0.00".to_owned() } else { text };
    assert!(!written.starts_with("-0.00"), "zero is written without a sign, got {written}");
    written
}

/// `family` as one family of a CSS `font-family` list: one of [`GENERIC_FAMILIES`] as its
/// keyword, any other name as a CSS string in single quotes, with its single quotes and
/// backslashes escaped by a backslash. `Fira & Sons` becomes `'Fira & Sons'`, `O'Neil` becomes
/// `'O\'Neil'`.
fn css_family(family: &str) -> String {
    assert!(!family.is_empty(), "a font has a family name");
    if GENERIC_FAMILIES.contains(&family) {
        return family.to_owned();
    }
    let mut quoted = String::from("'");
    for character in family.chars() {
        if matches!(character, '\'' | '\\') {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('\'');
    assert!(quoted.len() >= family.len() + 2, "a quoted family holds its name and two quotes");
    quoted
}

/// `text` with the characters that XML gives a meaning escaped, for content and attributes.
///
/// # Errors
///
/// A control character, which a line of text never needs, and XML 1.0 cannot hold below U+0020
/// but tab, line feed and carriage return; or U+FFFE or U+FFFF, which XML 1.0 cannot hold.
fn escaped(text: &str) -> Result<String> {
    let mut written = String::new();
    for character in text.chars() {
        ensure!(
            !character.is_control(),
            "the text {text:?} holds the control character {character:?}, which a scene's line \
             of text never holds"
        );
        ensure!(
            !matches!(u32::from(character), 0xFFFE | 0xFFFF),
            "the text {text:?} holds {character:?}, which XML 1.0 cannot hold"
        );
        match character {
            '&' => written.push_str("&amp;"),
            '<' => written.push_str("&lt;"),
            '>' => written.push_str("&gt;"),
            '"' => written.push_str("&quot;"),
            '\'' => written.push_str("&apos;"),
            other => written.push(other),
        }
    }
    assert!(written.len() >= text.len(), "escaping never shortens a text");
    Ok(written)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use image::{ImageFormat, Rgba, RgbaImage};

    use super::{BASE64_DIGITS, base64, write};
    use crate::scene::{
        Anchor, Colour, Font, Item, Markers, Point, Polyline, Raster, Rect, Rectangle, Scene, Size,
        Stroke, Text,
    };

    /// Black.
    const BLACK: Colour = Colour { red: 0, green: 0, blue: 0 };

    /// A line of black text at (1, 2), anchored at its end, in a font named `family`.
    fn text_item(content: &str, family: &str) -> Item {
        let font = Font { family: family.to_owned(), size: 10.0 };
        let position = Point { left: 1.0, top: 2.0 };
        let owned = content.to_owned();
        Item::Text(Text { position, anchor: Anchor::End, content: owned, font, colour: BLACK })
    }

    /// A scene 50 by 40 pixels of `items`.
    fn scene_of(items: Vec<Item>) -> Scene {
        Scene { size: Size { width: 50.0, height: 40.0 }, items: items.into() }
    }

    // Goal: a scene writes as the SVG text it should, element for element and character for
    // character: every kind of item but a raster, which has a test of its own, fills and outlines
    // present and absent, coordinates rounded to two decimals, a value that rounds to zero from
    // below written without a sign, and colours as `#rrggbb`. Method: write a scene of each item
    // and compare with the text written out here, which needs no stored snapshot.
    #[test]
    fn a_scene_writes_its_expected_svg_text() {
        let red = Colour { red: 200, green: 30, blue: 30 };
        let grey = Colour { red: 160, green: 160, blue: 160 };
        let points = [(0.0, 0.0), (10.5, -0.001), (1.0 / 3.0, 79.999)]
            .map(|(left, top)| Point { left, top });
        let line =
            Polyline { points: Box::new(points), stroke: Stroke { colour: red, width: 1.5 } };
        let centres = [Point { left: 20.0, top: 30.0 }, Point { left: 40.25, top: 50.0 }];
        let blue = Colour { red: 10, green: 20, blue: 255 };
        let dots = Markers { centres: Box::new(centres), radius: 2.5, fill: blue };
        let area = Rect { left: 5.0, top: 6.0, width: 100.0, height: 50.0 };
        let filled = Rectangle { area, fill: Some(grey), stroke: None };
        let outline = Some(Stroke { colour: BLACK, width: 1.0 });
        let outlined = Rectangle { area, fill: None, stroke: outline };
        let font = Font { family: "DejaVu Sans".to_owned(), size: 12.0 };
        let label = Text {
            position: Point { left: 60.0, top: 75.125_1 },
            anchor: Anchor::Middle,
            content: "x".to_owned(),
            font,
            colour: BLACK,
        };
        let items = vec![
            Item::Polyline(line),
            Item::Markers(dots),
            Item::Rectangle(filled),
            Item::Rectangle(outlined),
            Item::Text(label),
        ];
        let expected = concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="50.00" height="40.00" "#,
            r#"viewBox="0 0 50.00 40.00">"#,
            "\n",
            r#"<polyline points="0.00,0.00 10.50,0.00 0.33,80.00" fill="none" "#,
            r##"stroke="#c81e1e" stroke-width="1.50"/>"##,
            "\n",
            r##"<circle cx="20.00" cy="30.00" r="2.50" fill="#0a14ff"/>"##,
            "\n",
            r##"<circle cx="40.25" cy="50.00" r="2.50" fill="#0a14ff"/>"##,
            "\n",
            r##"<rect x="5.00" y="6.00" width="100.00" height="50.00" fill="#a0a0a0"/>"##,
            "\n",
            r#"<rect x="5.00" y="6.00" width="100.00" height="50.00" fill="none" "#,
            r##"stroke="#000000" stroke-width="1.00"/>"##,
            "\n",
            r#"<text x="60.00" y="75.13" font-family="&apos;DejaVu Sans&apos;" "#,
            r#"font-size="12.00" "#,
            r##"text-anchor="middle" fill="#000000">x</text>"##,
            "\n",
            "</svg>\n",
        );
        let written = write(&scene_of(items)).expect("an SVG text");
        assert_eq!(written, expected, "the SVG text of the scene");
    }

    // Goal: text and font names are escaped for XML, in content and in attributes, so that no
    // label can end an element or an attribute early; and a control character, which a line of
    // text never needs, is refused rather than dropped, one that XML 1.0 cannot hold (U+0007)
    // and one that it can (a line feed) alike, and so are U+FFFE and U+FFFF, which XML 1.0
    // cannot hold. Method: write a text of every character that XML gives a meaning and pin its
    // element; write a text holding U+0007, a font name holding a line feed, and texts and font
    // names holding U+FFFE and U+FFFF.
    #[test]
    fn text_is_escaped() {
        let marked = text_item(r#"a < b && "c" > 'd'"#, "Fira & Sons");
        let written = write(&scene_of(vec![marked])).expect("an SVG text");
        let element = concat!(
            r#"<text x="1.00" y="2.00" font-family="&apos;Fira &amp; Sons&apos;" "#,
            r##"font-size="10.00" text-anchor="end" fill="#000000">"##,
            "a &lt; b &amp;&amp; &quot;c&quot; &gt; &apos;d&apos;</text>\n",
        );
        assert!(written.contains(element), "the escaped element, in {written}");
        let bell = write(&scene_of(vec![text_item("bell\x07", "Sans")]))
            .expect_err("a control character is refused");
        assert!(bell.to_string().contains("control character"), "the refusal says why: {bell}");
        let family = write(&scene_of(vec![text_item("label", "Two\nLines")]))
            .expect_err("a control character in a font's name is refused");
        assert!(family.to_string().contains("control character"), "the refusal: {family}");
        for code in [0xFFFE, 0xFFFF] {
            let character = char::from_u32(code).expect("a scalar value");
            let content = format!("label {character}");
            let in_content = write(&scene_of(vec![text_item(&content, "Sans")]))
                .expect_err("a character XML cannot hold is refused in a text");
            assert!(in_content.to_string().contains("XML 1.0"), "the refusal: {in_content}");
            let name = format!("Sans {character}");
            let in_name = write(&scene_of(vec![text_item("label", &name)]))
                .expect_err("a character XML cannot hold is refused in a font's name");
            assert!(in_name.to_string().contains("XML 1.0"), "the refusal: {in_name}");
        }
    }

    // Goal: a font's family is written as one CSS family, which SVG's `font-family` reads as a
    // list: a name as a quoted CSS string, so that its spaces and commas stay part of it and its
    // single quotes and backslashes are escaped, and a generic family as its keyword. Method:
    // write texts in such fonts and pin each `font-family` attribute.
    #[test]
    fn a_font_family_is_written_as_one_css_family() {
        let families = [
            ("sans-serif", "sans-serif"),
            ("monospace", "monospace"),
            ("emoji", "&apos;emoji&apos;"),
            ("Source Sans 3", "&apos;Source Sans 3&apos;"),
            ("Times, Bold", "&apos;Times, Bold&apos;"),
            (r"O'Neil \ Sons", r"&apos;O\&apos;Neil \\ Sons&apos;"),
        ];
        for (family, attribute) in families {
            let written = write(&scene_of(vec![text_item("label", family)])).expect("SVG text");
            let expected = format!(r#" font-family="{attribute}" "#);
            assert!(written.contains(&expected), "{family:?} is written {expected}: {written}");
        }
    }

    /// The bytes that `text`, in base64, holds.
    fn decoded(text: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        for group in text.as_bytes().chunks(4) {
            let digits = group.iter().filter(|character| **character != b'=');
            let mut bits = 0_u32;
            let mut count = 0;
            for character in digits {
                let digit = BASE64_DIGITS.iter().position(|known| known == character);
                bits = (bits << 6) | u32::try_from(digit.expect("a digit")).expect("six bits");
                count += 1;
            }
            let [_, held @ ..] = (bits << (6 * (4 - count))).to_be_bytes();
            bytes.extend(held.iter().take(count - 1));
        }
        bytes
    }

    // Goal: a raster is embedded in the SVG as a PNG of one pixel per value, whatever the size it
    // is drawn at, and stretched over its place without smoothing. Method: write a raster of 3 by 2
    // pixels of different colours over an area 30 times as wide and 10 times as high, pin the
    // element around its data, and decode the data back to the same pixels.
    #[test]
    fn a_raster_is_embedded_as_png_at_one_pixel_per_value() {
        let pixels = RgbaImage::from_fn(3, 2, |column, row| {
            let [red, green] = [column, row].map(|side| u8::try_from(side * 100).expect("small"));
            Rgba([red, green, 7, 255])
        });
        let area = Rect { left: 5.0, top: 6.0, width: 90.0, height: 20.0 };
        let item = Item::Raster(Raster { area, pixels: Arc::new(pixels.clone()) });
        let written = write(&scene_of(vec![item])).expect("an SVG text");
        let opening = concat!(
            r#"<image x="5.00" y="6.00" width="90.00" height="20.00" "#,
            r#"preserveAspectRatio="none" image-rendering="pixelated" "#,
            r#"href="data:image/png;base64,"#,
        );
        let (_, after) = written.split_once(opening).expect("the image element");
        let (encoded, rest) = after.split_once('"').expect("the end of the data");
        assert_eq!(rest, "/>\n</svg>\n", "the element ends after its data");
        let png = image::load_from_memory_with_format(&decoded(encoded), ImageFormat::Png);
        let embedded = png.expect("a PNG").into_rgba8();
        assert_eq!(embedded.dimensions(), (3, 2), "one pixel per value");
        assert_eq!(embedded, pixels, "the raster's own pixels");
    }

    // Goal: base64 is the standard's, padding included. Method: the test vectors of RFC 4648,
    // section 10, and three bytes whose digits are the alphabet's last two.
    #[test]
    fn base64_matches_the_vectors_of_its_standard() {
        let vectors = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (text, expected) in vectors {
            assert_eq!(base64(text.as_bytes()), expected, "{text:?} in base64");
        }
        assert_eq!(base64(&[0xFB, 0xEF, 0xFF]), "++//", "the last two digits");
    }

    // Goal: each anchor is written as SVG's name for it. Method: write a text at each anchor and
    // pin its `text-anchor` attribute.
    #[test]
    fn an_anchor_is_written_by_its_svg_name() {
        let names = [(Anchor::Start, "start"), (Anchor::Middle, "middle"), (Anchor::End, "end")];
        for (anchor, name) in names {
            let Item::Text(text) = text_item("label", "Sans") else { unreachable!("a text") };
            let scene = scene_of(vec![Item::Text(Text { anchor, ..text })]);
            let written = write(&scene).expect("an SVG text");
            let expected = format!(r#" text-anchor="{name}" "#);
            assert!(written.contains(&expected), "{anchor:?} is written {expected}: {written}");
        }
    }
}
