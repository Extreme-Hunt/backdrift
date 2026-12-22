//! Reads the `#iChannel`, `#iUniform` and `#include` lines of a shader file. They say which
//! textures, passes and adjustable values it needs, the same way as in the "Shader Toy" extension
//! for VS Code, so that files work in both.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::player::permanent;

/// Shaders larger than this are not written by people.
pub const MAX_SOURCE: u64 = 512 * 1024;
pub const MAX_CONTROLS: usize = 32;
/// Every pass keeps two pictures in memory, so this also limits that.
pub const MAX_PASSES: usize = 8;
const MAX_INCLUDES: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Image(PathBuf),
    /// Another shader, drawn before this one.
    Pass(PathBuf),
    /// What this pass drew in the previous frame.
    Myself,
    Audio,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub source: Source,
    pub sharp: bool,
    pub repeat: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ControlKind {
    Number { whole: bool, min: f32, max: f32 },
    Switch,
    Color,
}

/// A value that the user can adjust.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub name: String,
    pub kind: ControlKind,
    pub initial: [f32; 4],
}

#[derive(Default, Debug)]
pub struct Recipe {
    /// The code without the special lines, but with the same line numbers.
    pub code: String,
    pub channels: [Option<Channel>; 4],
    pub controls: Vec<Control>,
}

/// Reads a text file. Comments may be in any encoding, so odd bytes are not an error.
fn read(path: &Path) -> Result<String> {
    let size = std::fs::metadata(path)
        .with_context(|| format!("{} cannot be read", path.display()))?
        .len();
    if size > MAX_SOURCE {
        return Err(permanent("this file is too large to be a shader"));
    }
    let bytes = std::fs::read(path)?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

pub fn load(path: &Path) -> Result<Recipe> {
    let mut recipe = Recipe::default();
    let text = read(path)?;
    let mut includes = 0;
    recipe.code = add(&mut recipe, &text, path, &mut includes)?;
    Ok(recipe)
}

/// The adjustable values of a shader and all of its passes. They share them by name.
pub fn controls(path: &Path) -> Result<Vec<Control>> {
    let mut files = vec![path.to_path_buf()];
    let mut controls: Vec<Control> = Vec::new();
    let mut index = 0;
    while let Some(file) = files.get(index).cloned() {
        // Problems in other passes are reported when they are opened, together with their name.
        let recipe = match load(&file) {
            Ok(recipe) => recipe,
            Err(error) if index == 0 => return Err(error),
            Err(_) => Recipe::default(),
        };
        for control in recipe.controls {
            if controls.iter().all(|known| known.name != control.name) {
                controls.push(control);
            }
        }
        for channel in recipe.channels.into_iter().flatten() {
            if let Source::Pass(pass) = channel.source
                && !files.contains(&pass)
                && files.len() < MAX_PASSES
            {
                files.push(pass);
            }
        }
        index += 1;
    }
    if controls.len() > MAX_CONTROLS {
        return Err(permanent(format!(
            "a shader can have at most {MAX_CONTROLS} #iUniform values"
        )));
    }
    Ok(controls)
}

fn add(recipe: &mut Recipe, text: &str, path: &Path, includes: &mut usize) -> Result<String> {
    let mut code = String::with_capacity(text.len());
    for (index, line) in text.lines().enumerate() {
        let wrong = |what: &str| permanent(format!("line {}: {what}", index + 1));
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("#iChannel") {
            channel(recipe, rest, path).map_err(|what| wrong(&what))?;
        } else if let Some(rest) = trimmed.strip_prefix("#iUniform") {
            let control = control(rest).ok_or_else(|| {
                wrong("expected something like #iUniform float Speed = 1.0 in { 0.0, 2.0 }")
            })?;
            recipe.controls.retain(|known| known.name != control.name);
            recipe.controls.push(control);
        } else if let Some(rest) = trimmed.strip_prefix("#include") {
            *includes += 1;
            if *includes > MAX_INCLUDES {
                return Err(wrong("too many #include lines"));
            }
            let file = quoted(rest).and_then(|name| beside(path, name));
            let file = file.ok_or_else(|| wrong("expected #include \"file.glsl\""))?;
            code.push_str(&add(recipe, &read(&file)?, &file, includes)?);
        } else if trimmed.starts_with("#iKeyboard") {
            return Err(wrong("wallpapers cannot use the keyboard"));
        } else {
            code.push_str(line);
        }
        code.push('\n');
    }
    Ok(code)
}

fn quoted(text: &str) -> Option<&str> {
    text.trim().strip_prefix('"')?.split_once('"').map(|(inside, _)| inside)
}

/// A file named in a shader. Network paths are refused: opening one tells its owner who you are.
fn beside(shader: &Path, name: &str) -> Option<PathBuf> {
    let name = name.strip_prefix("file://").unwrap_or(name);
    let is_web = name.contains("://");
    let name = name.replace('/', "\\");
    let is_network = is_web || name.starts_with("\\\\");
    (!name.is_empty() && !is_network).then(|| shader.parent().unwrap_or(shader).join(name))
}

/// Reads what comes after `#iChannel`, such as `0 "file://a.png"` or `0::WrapMode "Repeat"`.
fn channel(recipe: &mut Recipe, rest: &str, path: &Path) -> Result<(), String> {
    let number = rest.chars().next().and_then(|digit| digit.to_digit(10)).unwrap_or(9) as usize;
    let slot = recipe.channels.get_mut(number).ok_or("channels are numbered from 0 to 3")?;
    let rest = &rest[1..];
    let value = |text| quoted(text).ok_or_else(|| "expected a value in quotes".to_string());
    if let Some(option) = rest.strip_prefix("::") {
        let (name, text) = option.split_once(char::is_whitespace).unwrap_or((option, ""));
        let value = value(text)?;
        // Options of a channel that does not exist have no effect.
        let Some(channel) = slot else { return Ok(()) };
        match name {
            "MinFilter" | "MagFilter" => channel.sharp = value.starts_with("Nearest"),
            "WrapMode" => channel.repeat = value == "Repeat",
            "Type" if value != "Texture2D" => return Err("only flat textures work".into()),
            _ => {}
        }
        return Ok(());
    }
    let value = value(rest)?;
    let source = match value {
        "self" => Source::Myself,
        "audio" => Source::Audio,
        "keyboard" => return Err("wallpapers cannot use the keyboard".into()),
        name => {
            let file = beside(path, name).ok_or("textures have to be files on this PC")?;
            let extension = file.extension().unwrap_or_default().to_ascii_lowercase();
            if crate::player::SHADER_EXTENSIONS.iter().any(|known| extension == *known) {
                Source::Pass(file)
            } else {
                Source::Image(file)
            }
        }
    };
    let repeat = matches!(source, Source::Image(_));
    *slot = Some(Channel { source, sharp: false, repeat });
    Ok(())
}

/// Reads what comes after `#iUniform`, such as ` float Speed = 1.0 in { 0.0, 2.0 }`.
fn control(rest: &str) -> Option<Control> {
    let rest = rest.split("//").next()?;
    let (declaration, value) = rest.split_once('=')?;
    let mut words = declaration.split_whitespace();
    let (kind, name) = (words.next()?, words.next()?);
    let is_name = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.starts_with(|c: char| c.is_ascii_digit());
    if !is_name || words.next().is_some() {
        return None;
    }
    let (value, range) = match value.split_once(" in ") {
        Some((value, range)) => (value, Some(range)),
        None => (value, None),
    };
    let numbers = |text: &str, open: char, close: char| -> Option<Vec<f32>> {
        let inside = text.split_once(open)?.1.split_once(close)?.0;
        inside.split(',').map(number).collect()
    };
    let value = value.trim().trim_end_matches(';').trim();
    let (kind, initial) = match kind {
        "float" | "int" => {
            let initial = number(value)?;
            let (min, max) = match range {
                Some(range) => match numbers(range, '{', '}')?[..] {
                    [min, max] if min < max => (min, max),
                    _ => return None,
                },
                None => (initial.min(0.0), initial.max(0.5) * 2.0),
            };
            (ControlKind::Number { whole: kind == "int", min, max }, [initial, 0.0, 0.0, 0.0])
        }
        "bool" => {
            let initial = f32::from(value.parse::<bool>().ok()?);
            (ControlKind::Switch, [initial, 0.0, 0.0, 0.0])
        }
        "color3" => match numbers(value, '(', ')')?[..] {
            [all] => (ControlKind::Color, [all, all, all, 0.0]),
            [red, green, blue] => (ControlKind::Color, [red, green, blue, 0.0]),
            _ => return None,
        },
        _ => return None,
    };
    Some(Control { name: name.into(), kind, initial })
}

fn number(text: &str) -> Option<f32> {
    text.trim().trim_end_matches('f').parse().ok().filter(|number: &f32| number.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, text: &str) -> Result<Recipe> {
        let folder = crate::config::test_dir(&format!("recipe-{name}"));
        std::fs::write(folder.join("common.glsl"), "float two() { return 2.0; }\n").unwrap();
        std::fs::write(folder.join("main.glsl"), text).unwrap();
        load(&folder.join("main.glsl"))
    }

    #[test]
    fn channels_are_read() {
        let recipe = read(
            "channels",
            "#iChannel0 \"file://pictures/noise.png\"\n#iChannel0::MagFilter \"Nearest\"\n\
             #iChannel1 \"self\"\n#iChannel2 \"file://a.glsl\"\n  #iChannel3 \"audio\"\ncode",
        )
        .unwrap();
        let [Some(image), Some(own), Some(pass), Some(audio)] = &recipe.channels else { panic!() };
        assert!(matches!(&image.source, Source::Image(path) if path.ends_with("noise.png")));
        assert!(image.sharp && image.repeat);
        assert_eq!((&own.source, own.repeat), (&Source::Myself, false));
        assert!(matches!(&pass.source, Source::Pass(path) if path.ends_with("a.glsl")));
        assert_eq!(audio.source, Source::Audio);
        assert_eq!(recipe.code, "\n\n\n\n\ncode\n", "line numbers stay the same");
    }

    #[test]
    fn controls_are_read() {
        let recipe = read(
            "controls",
            "#iUniform float Speed = 1.5 in { 0.0, 4.0 } // comment\n#iUniform int Count = 3 in {1, 9}\n\
             #iUniform bool Fog = true\n#iUniform color3 Sky = color3(0.1, 0.2, 1.0)\n",
        )
        .unwrap();
        let kinds: Vec<_> = recipe.controls.iter().map(|control| control.kind).collect();
        assert_eq!(
            kinds,
            [
                ControlKind::Number { whole: false, min: 0.0, max: 4.0 },
                ControlKind::Number { whole: true, min: 1.0, max: 9.0 },
                ControlKind::Switch,
                ControlKind::Color
            ]
        );
        assert_eq!(recipe.controls[3].initial, [0.1, 0.2, 1.0, 0.0]);
    }

    #[test]
    fn includes_are_inserted() {
        let recipe = read("include", "#include \"common.glsl\"\ncode").unwrap();
        assert!(recipe.code.starts_with("float two()") && recipe.code.ends_with("code\n"));
        let error = read("endless", "#include \"main.glsl\"").unwrap_err();
        assert!(error.to_string().contains("too many"), "{error}");
    }

    #[test]
    fn mistakes_and_network_files_are_refused() {
        for (name, text) in [
            ("web", "#iChannel0 \"https://example.com/a.png\""),
            ("share", "#iChannel0 \"file:////server/share/a.png\""),
            ("number", "#iChannel7 \"a.png\""),
            ("uniform", "#iUniform float x"),
            ("name", "#iUniform float a;b = 1.0"),
            ("range", "#iUniform float x = 1.0 in { 2.0, 1.0 }"),
        ] {
            let error = read(name, &format!("\n{text}")).unwrap_err().to_string();
            assert!(error.starts_with("line 2: "), "{error}");
        }
    }
}
