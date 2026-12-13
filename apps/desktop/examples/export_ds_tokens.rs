use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const ROOT_PX: f64 = 16.0;

const DEFAULT_TOKENS: &str = "ds-design-system/src/lib/tokens/tokens.json";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let tokens_path = match std::env::args().nth(1) {
        Some(path) => PathBuf::from(path),
        None => {
            let from_env = std::env::var_os("SCREENROOM_DS_TOKENS").map(PathBuf::from);
            match from_env {
                Some(path) => path,
                None => default_tokens_path()?,
            }
        }
    };
    if !tokens_path.is_file() {
        return Err(format!(
            "{} is not a file. Pass the private tokens.json path explicitly.",
            tokens_path.display()
        )
        .into());
    }

    let raw = std::fs::read_to_string(&tokens_path)?;
    let tokens: Value = serde_json::from_str(&raw)?;
    let revision = design_system_revision(&tokens_path);

    let resolver = Resolver { tokens: &tokens };
    let dark = tokens
        .get("semantic")
        .and_then(|semantic| semantic.get("dark"))
        .ok_or("tokens.json has no `semantic.dark` group; the design system changed shape")?;

    let mut palette = Vec::new();
    for (field, role) in [
        ("background", "background"),
        ("surface1", "surface1"),
        ("surface2", "surface2"),
        ("surface3", "surface3"),
        ("foreground", "foreground"),
        ("ink_muted", "inkMuted"),
        ("signal", "signal"),
        ("signal_foreground", "focusForeground"),
        ("focus_surface", "focusSurface"),
        ("focus_foreground", "focusForeground"),
        ("destructive", "destructive"),
        ("destructive_foreground", "destructiveForeground"),
        ("hair", "hair"),
        ("disabled_foreground", "disabledForeground"),
    ] {
        let raw_value = dark
            .get(role)
            .ok_or_else(|| format!("semantic.dark.{role} is missing"))?;
        let rgba = resolver.color(raw_value)?;
        palette.push(format!(
            "        {field}: color({:.4}, {:.4}, {:.4}, {:.4}),",
            rgba.0, rgba.1, rgba.2, rgba.3
        ));
    }

    let type_scale = scale(
        &tokens,
        "typeScale",
        ROOT_PX,
        &[
            "micro", "caption", "label", "body", "bodyLg", "lead", "subtitle", "titleSm", "title",
            "titleLg",
        ],
    )?;
    let radius = scale(
        &tokens,
        "radius",
        ROOT_PX,
        &["small", "control", "surface", "overlay", "full"],
    )?;
    let control = scale(&tokens, "control", ROOT_PX, &["sm", "md", "lg"])?;
    let spacing = scale(
        &tokens,
        "space",
        ROOT_PX,
        &["shellPad", "contentPad", "section", "fieldX", "fieldY"],
    )?;

    let provenance = format_provenance(revision.as_deref());

    let mut out = String::new();
    out.push_str(
        "use crate::design::{ControlScale, Palette, RadiusScale, Spacing, Tokens, TypeScale, color};\n\n\
         pub const PINNED: Tokens = Tokens {\n    palette: Palette {\n",
    );
    for line in &palette {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("    },\n");
    out.push_str(&format!(
        "    type_scale: TypeScale {{\n{}\n    }},\n",
        type_scale
    ));
    out.push_str(&format!(
        "    radius: RadiusScale {{\n{}\n    }},\n",
        radius
    ));
    out.push_str(&format!(
        "    control: ControlScale {{\n{}\n    }},\n",
        control
    ));
    out.push_str(&format!("    spacing: Spacing {{\n{}\n    }},\n", spacing));
    out.push_str(&format!("    provenance: {provenance:?},\n}};\n"));

    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/design/ds_pinned.rs");
    std::fs::write(&target, out)?;
    println!("wrote {}", target.display());
    println!("provenance: {provenance}");
    println!(
        "This file is Git-ignored. Rebuild to pick it up (`cargo build -p screenroom-desktop`)."
    );
    Ok(())
}

fn default_tokens_path() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let path = default_tokens_path_in(Path::new(&home));
    if path.is_file() {
        return Ok(path);
    }
    Err(format!(
        "no tokens.json at {}; pass a path or set SCREENROOM_DS_TOKENS",
        path.display()
    )
    .into())
}

fn default_tokens_path_in(home: &Path) -> PathBuf {
    home.join("Desktop/projects").join(DEFAULT_TOKENS)
}

fn format_provenance(revision: Option<&str>) -> String {
    match revision
        .map(str::trim)
        .filter(|revision| !revision.is_empty())
    {
        Some(revision) => format!("ds-design-system@{revision} semantic.dark"),
        None => "ds-design-system (revision unknown) semantic.dark".to_string(),
    }
}

fn design_system_revision(tokens_path: &Path) -> Option<String> {
    let repo = tokens_path
        .parent()?
        .ancestors()
        .find(|candidate| candidate.join(".git").exists())?;
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

struct Resolver<'a> {
    tokens: &'a Value,
}

impl Resolver<'_> {
    fn color(&self, value: &Value) -> Result<(f64, f64, f64, f64), Box<dyn std::error::Error>> {
        let resolved = self.resolve(value, 0)?;
        let object = resolved
            .as_object()
            .ok_or_else(|| format!("expected a colour token, found {resolved}"))?;
        let alpha = object.get("alpha").and_then(Value::as_f64).unwrap_or(1.0);
        let space = object
            .get("colorSpace")
            .and_then(Value::as_str)
            .ok_or("colour token has no colorSpace")?;
        let components = object
            .get("components")
            .and_then(Value::as_array)
            .ok_or("colour token has no components")?;
        let numbers: Vec<f64> = components
            .iter()
            .map(|component| component.as_f64().unwrap_or(0.0))
            .collect();
        match space {
            "oklch" => {
                let (l, c, h) = (
                    numbers.first().copied().unwrap_or(0.0),
                    numbers.get(1).copied().unwrap_or(0.0),
                    numbers.get(2).copied().unwrap_or(0.0),
                );
                let (r, g, b) = oklch_to_srgb(l, c, h);
                Ok((r, g, b, alpha))
            }
            "srgb" => Ok((
                numbers.first().copied().unwrap_or(0.0),
                numbers.get(1).copied().unwrap_or(0.0),
                numbers.get(2).copied().unwrap_or(0.0),
                alpha,
            )),
            other => Err(format!("unsupported colour space {other:?}").into()),
        }
    }

    fn resolve(&self, value: &Value, depth: usize) -> Result<Value, Box<dyn std::error::Error>> {
        if depth > 8 {
            return Err("token alias chain is too deep".into());
        }
        if let Some(alias) = value.as_str()
            && let Some(path) = alias
                .strip_prefix('{')
                .and_then(|rest| rest.strip_suffix('}'))
        {
            let mut current = self.tokens;
            for segment in path.split('.') {
                current = current
                    .get(segment)
                    .ok_or_else(|| format!("alias {alias} does not resolve"))?;
            }
            let inner = current
                .get("$value")
                .cloned()
                .unwrap_or_else(|| current.clone());
            return self.resolve(&inner, depth + 1);
        }
        if let Some(inner) = value.get("$value") {
            return self.resolve(inner, depth + 1);
        }
        Ok(value.clone())
    }
}

fn scale(
    tokens: &Value,
    group: &str,
    root_px: f64,
    fields: &[&str],
) -> Result<String, Box<dyn std::error::Error>> {
    let node = tokens
        .get(group)
        .ok_or_else(|| format!("tokens.json has no `{group}` group"))?;
    let mut lines = String::new();
    for field in fields {
        let entry = node
            .get(field)
            .ok_or_else(|| format!("{group}.{field} is missing"))?;

        let entry = entry.get("$value").unwrap_or(entry);

        let value = entry.get("value").unwrap_or(entry);
        let unit = entry.get("unit").and_then(Value::as_str).unwrap_or("px");
        let number = value
            .as_f64()
            .ok_or_else(|| format!("{group}.{field} is not a number"))?;
        let pixels = if unit == "rem" {
            number * root_px
        } else {
            number
        };

        let rust_name: String = field
            .chars()
            .map(|character| {
                if character.is_ascii_uppercase() {
                    format!("_{}", character.to_ascii_lowercase())
                } else {
                    character.to_string()
                }
            })
            .collect();
        lines.push_str(&format!("        {rust_name}: {pixels:.4},\n"));
    }
    Ok(lines.trim_end().to_string())
}

fn oklch_to_srgb(l: f64, c: f64, h_degrees: f64) -> (f64, f64, f64) {
    let h = h_degrees.to_radians();
    let a = c * h.cos();
    let b = c * h.sin();

    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;

    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);

    let r = 4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3;
    let g = -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3;
    let bl = -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701_0 * s3;

    (encode(clamp01(r)), encode(clamp01(g)), encode(clamp01(bl)))
}

fn clamp01(value: f64) -> f64 {
    value.clamp(0.0, 1.0)
}

fn encode(value: f64) -> f64 {
    if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_tokens_points_to_ds_design_system() {
        assert_eq!(
            DEFAULT_TOKENS,
            "ds-design-system/src/lib/tokens/tokens.json"
        );
        assert_eq!(
            default_tokens_path_in(Path::new("/tmp/home")),
            PathBuf::from("/tmp/home/Desktop/projects/ds-design-system/src/lib/tokens/tokens.json")
        );
    }

    #[test]
    fn format_provenance_includes_trimmed_revision() {
        assert_eq!(
            format_provenance(Some("d0be6b2")),
            "ds-design-system@d0be6b2 semantic.dark"
        );
        assert_eq!(
            format_provenance(Some("  abc1234\n")),
            "ds-design-system@abc1234 semantic.dark"
        );
    }

    #[test]
    fn format_provenance_falls_back_on_missing_or_blank_revision() {
        for revision in [None, Some(""), Some("   "), Some("\t\n")] {
            assert_eq!(
                format_provenance(revision),
                "ds-design-system (revision unknown) semantic.dark"
            );
        }
    }
}
