use crate::profile_avatar::ProfileAvatar;
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

#[cfg(windows)]
pub(crate) mod library;

pub(crate) struct SteamProfile {
    pub(crate) nickname: String,
    pub(crate) avatar: Option<ProfileAvatar>,
}

pub(crate) fn nickname() -> Option<String> {
    local_profile(false).map(|profile| profile.nickname)
}

pub(crate) fn local_profile(include_avatar: bool) -> Option<SteamProfile> {
    // Isolated UI fixtures must never import the operator's real Steam profile.
    if cfg!(test) {
        return None;
    }
    #[cfg(windows)]
    let root = windows_registry::CURRENT_USER
        .open("Software\\Valve\\Steam")
        .ok()?
        .get_string("SteamPath")
        .ok()
        .map(PathBuf::from)?;
    #[cfg(not(windows))]
    let root = PathBuf::from(std::env::var("HOME").ok()?).join(".steam/steam");
    read_profile(&root.join("config"), include_avatar)
}

fn read_vdf(path: &Path) -> Option<String> {
    const MAX_VDF_BYTES: u64 = 1024 * 1024;
    let file = File::open(path).ok()?;
    let mut text = String::new();
    if file
        .take(MAX_VDF_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?
        > MAX_VDF_BYTES as usize
    {
        return None;
    }
    Some(text)
}

fn read_profile(config: &Path, include_avatar: bool) -> Option<SteamProfile> {
    let (account_id, nickname) = from_vdf(&read_vdf(&config.join("loginusers.vdf"))?)?;
    let avatar = if include_avatar
        && account_id.len() == 17
        && account_id.bytes().all(|byte| byte.is_ascii_digit())
    {
        let cache = config.join("avatarcache");
        ["png", "jpg", "jpeg"].into_iter().find_map(|extension| {
            ProfileAvatar::import(&cache.join(format!("{account_id}.{extension}"))).ok()
        })
    } else {
        None
    };
    Some(SteamProfile { nickname, avatar })
}

#[derive(Debug)]
enum Value {
    Text(String),
    Object(HashMap<String, Value>),
}
fn from_vdf(text: &str) -> Option<(String, String)> {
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
        .map(|(_, _, id, nickname)| (id.clone(), nickname))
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
    use std::fs;

    #[test]
    fn imports_only_the_selected_accounts_cached_avatar() -> anyhow::Result<()> {
        let config = crate::storage::test_fixture_root().join(format!(
            "steam-avatar-{}",
            crate::networking::room::random_id()
        ));
        let cache = config.join("avatarcache");
        fs::create_dir_all(&cache)?;
        let logins = config.join("loginusers.vdf");
        let users = r#""users" {
            "76561198000000001" {"PersonaName" "Old" "Timestamp" "900"}
            "76561198000000002" {"PersonaName" "Current" "MostRecent" "1" "Timestamp" "100"}
        }"#;
        fs::write(&logins, users)?;
        let expected = ProfileAvatar::solid_for_test([10, 20, 30, 255]);
        fs::write(cache.join("76561198000000001.png"), expected.png())?;
        let path = cache.join("76561198000000002.png");
        let selected = read_profile(&config, true).unwrap();
        assert_eq!(selected.nickname, "Current");
        assert!(selected.avatar.is_none());
        fs::write(&path, b"broken image")?;
        assert!(read_profile(&config, true).unwrap().avatar.is_none());
        fs::write(&path, expected.png())?;
        assert_eq!(
            read_profile(&config, true).unwrap().avatar,
            Some(expected.clone())
        );
        assert!(read_profile(&config, false).unwrap().avatar.is_none());
        fs::write(config.join("outside.png"), expected.png())?;
        fs::write(&logins, users.replace("76561198000000002", "../outside"))?;
        assert!(read_profile(&config, true).unwrap().avatar.is_none());
        fs::remove_dir_all(config)?;
        Ok(())
    }

    #[test]
    fn selects_most_recent_account_and_handles_escaped_names() {
        let text = r#""users" { "1" {"PersonaName" "Old" "MostRecent" "0" "Timestamp" "900"} "2" {"PersonaName" "Друг \"42\"" "MostRecent" "1" "Timestamp" "100"}}"#;
        assert_eq!(from_vdf(text), Some(("2".into(), "Друг \"42\"".into())));
    }
    #[test]
    fn missing_or_corrupt_steam_is_optional() {
        assert!(from_vdf("\"users\" {").is_none());
        assert!(from_vdf("\"users\" { }").is_none());
    }
}
