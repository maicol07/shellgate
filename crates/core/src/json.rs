//! Writes JSON exactly as XPipe does. Any other layout would turn each edit
//! into a rewrite of the whole file in the git history.

use serde_json::Value;

pub fn to_string(value: &Value) -> String {
    let mut out = String::new();
    write(value, 0, &mut out);
    out
}

fn write(value: &Value, depth: usize, out: &mut String) {
    match value {
        Value::Object(o) if o.is_empty() => out.push_str("{ }"),
        Value::Object(o) => {
            for (i, (key, value)) in o.iter().enumerate() {
                out.push_str(if i == 0 { "{\n" } else { ",\n" });
                out.push_str(&"  ".repeat(depth + 1));
                out.push_str(&Value::from(key.as_str()).to_string());
                out.push_str(" : ");
                write(value, depth + 1, out);
            }
            out.push('\n');
            out.push_str(&"  ".repeat(depth));
            out.push('}');
        }
        Value::Array(a) if a.is_empty() => out.push_str("[ ]"),
        Value::Array(a) => {
            for (i, value) in a.iter().enumerate() {
                out.push_str(if i == 0 { "[ " } else { ", " });
                write(value, depth, out);
            }
            out.push_str(" ]");
        }
        _ => out.push_str(&value.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_layout_of_xpipe() {
        let text =
            "{\n  \"b\" : [ \"x\", {\n    \"è\" : 1.0\n  } ],\n  \"a\" : [ ],\n  \"n\" : null,\n  \"o\" : { }\n}";
        assert_eq!(to_string(&serde_json::from_str(text).unwrap()), text);
    }

    /// `SHELLGATE_VAULT=... cargo test -- --ignored real_vault`
    #[test]
    #[ignore = "needs a real vault, which it only reads"]
    fn keeps_a_real_vault() {
        let dir = std::path::PathBuf::from(std::env::var_os("SHELLGATE_VAULT").unwrap()).join("stores");
        let mut files = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            for name in ["entry.json", "store.json"] {
                let path = entry.as_ref().unwrap().path().join(name);
                let text = std::fs::read_to_string(&path).unwrap();
                assert!(to_string(&serde_json::from_str(&text).unwrap()) == text, "{}", path.display());
                files += 1;
            }
        }
        assert!(files > 0);
    }
}
