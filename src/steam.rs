use std::{collections::HashMap, path::PathBuf};

pub fn nickname() -> Option<String> {
    #[cfg(windows)]
    let root = windows_registry::CURRENT_USER
        .open("Software\\Valve\\Steam")
        .ok()?
        .get_string("SteamPath")
        .ok()
        .map(PathBuf::from)?;
    #[cfg(not(windows))]
    let root = PathBuf::from(std::env::var("HOME").ok()?).join(".steam/steam");
    let path = root.join("config/loginusers.vdf");
    if std::fs::metadata(&path).ok()?.len() > 1024 * 1024 {
        return None;
    }
    from_vdf(&std::fs::read_to_string(path).ok()?)
}

#[derive(Debug)]
enum Value {
    Text(String),
    Object(HashMap<String, Value>),
}
fn from_vdf(text: &str) -> Option<String> {
    let tokens = tokenize(text)?;
    let mut index = 0;
    let tree = parse(&tokens, &mut index, 0)?;
    let Value::Object(users) = tree.get("users")? else {
        return None;
    };
    let mut accounts = users
        .iter()
        .filter_map(|(id, value)| {
            let Value::Object(fields) = value else {
                return None;
            };
            let Value::Text(name) = fields.get("personaname")? else {
                return None;
            };
            let name = name.trim();
            if name.is_empty() {
                return None;
            }
            let recent = matches!(fields.get("mostrecent"),Some(Value::Text(value))if value=="1");
            let timestamp = match fields.get("timestamp") {
                Some(Value::Text(value)) => value.parse::<u64>().unwrap_or(0),
                _ => 0,
            };
            Some((
                recent,
                timestamp,
                id,
                name.chars().take(40).collect::<String>(),
            ))
        })
        .collect::<Vec<_>>();
    accounts.sort_by(|left_account, right_account| {
        right_account
            .0
            .cmp(&left_account.0)
            .then(right_account.1.cmp(&left_account.1))
            .then(left_account.2.cmp(right_account.2))
    });
    accounts
        .into_iter()
        .next()
        .map(|selected_account| selected_account.3)
}
fn tokenize(text: &str) -> Option<Vec<String>> {
    let mut chars = text.chars().peekable();
    let mut tokens = vec![];
    while let Some(character) = chars.next() {
        match character {
            '\u{feff}' => {}
            character if character.is_whitespace() => {}
            '{' | '}' => tokens.push(character.to_string()),
            '/' => {
                if chars.next() != Some('/') {
                    return None;
                }
                for character in chars.by_ref() {
                    if character == '\n' {
                        break;
                    }
                }
            }
            '"' => {
                let mut value = String::new();
                let mut closed = false;
                while let Some(character) = chars.next() {
                    if character == '"' {
                        closed = true;
                        break;
                    }
                    if character == '\\' {
                        value.push(match chars.next()? {
                            'n' => '\n',
                            't' => '\t',
                            other => other,
                        });
                    } else {
                        value.push(character);
                    }
                }
                if !closed {
                    return None;
                }
                tokens.push(value);
            }
            _ => return None,
        }
    }
    Some(tokens)
}
fn parse(tokens: &[String], index: &mut usize, depth: usize) -> Option<HashMap<String, Value>> {
    if depth > 8 {
        return None;
    }
    let mut result = HashMap::new();
    while *index < tokens.len() {
        if tokens[*index] == "}" {
            *index += 1;
            return (depth > 0).then_some(result);
        }
        let key = tokens.get(*index)?.to_lowercase();
        *index += 1;
        let value = tokens.get(*index)?;
        *index += 1;
        let value = if value == "{" {
            Value::Object(parse(tokens, index, depth + 1)?)
        } else if value == "}" {
            return None;
        } else {
            Value::Text(value.clone())
        };
        result.insert(key, value);
    }
    (depth == 0).then_some(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selects_most_recent_account_and_handles_escaped_names() {
        let text = r#""users" { "1" {"PersonaName" "Old" "MostRecent" "0" "Timestamp" "900"} "2" {"PersonaName" "Друг \"42\"" "MostRecent" "1" "Timestamp" "100"}}"#;
        assert_eq!(from_vdf(text).as_deref(), Some("Друг \"42\""));
    }
    #[test]
    fn missing_or_corrupt_steam_is_optional() {
        assert!(from_vdf("\"users\" {").is_none());
        assert!(from_vdf("\"users\" { }").is_none());
    }
}
