/// Quotes one argument for a remote POSIX shell or fish.
///
/// Fish processes backslashes inside single quotes, POSIX shells do not, so
/// backslashes and single quotes are always emitted outside the quotes, where
/// both agree.
pub fn quote(argument: &str) -> String {
    let mut out = String::with_capacity(argument.len() + 2);
    out.push('\'');
    for c in argument.chars() {
        match c {
            '\'' | '\\' => {
                out.push_str("'\\");
                out.push(c);
                out.push('\'');
            }
            _ => out.push(c),
        }
    }
    out.push('\'');
    out
}

pub fn join(arguments: &[String]) -> String {
    arguments.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_special_characters_out_of_the_shell() {
        assert_eq!(quote(""), "''");
        assert_eq!(quote("a b $HOME `x` \"q\""), "'a b $HOME `x` \"q\"'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote(r"a\b"), r"'a'\\'b'");
    }
}
