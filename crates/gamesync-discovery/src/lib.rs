mod catalog;
mod folder;
mod saves;
mod steam;
#[cfg(windows)]
mod windows;

use serde::Serialize;
use std::{
    collections::HashSet,
    env, fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize)]
pub struct Installation {
    pub store: &'static str,
    pub store_id: String,
    pub title: String,
    pub directory: PathBuf,
    pub executable: Option<PathBuf>,
    pub proton_prefix: Option<PathBuf>,
    pub candidates: Vec<PathBuf>,
}

pub fn discover(catalog: Option<&Path>) -> Result<Vec<Installation>, String> {
    complete_discovery(installed_games(), catalog)
}

fn installed_games() -> Vec<Installation> {
    let games = steam::find(&steam_roots());
    #[cfg(windows)]
    let games = {
        let mut games = games;
        games.extend(windows::find());
        games
    };
    games
}

fn complete_discovery(
    mut games: Vec<Installation>,
    catalog: Option<&Path>,
) -> Result<Vec<Installation>, String> {
    if !games.is_empty() || catalog.is_some() {
        match catalog {
            Some(path) => catalog::suggest(path, &mut games)?,
            None => catalog::suggest_embedded(&mut games)?,
        }
    }
    saves::suggest(&mut games);
    let mut games = deduplicate(games);
    games.sort_by_cached_key(|game| game.title.to_lowercase());
    Ok(games)
}

pub fn discover_folder(root: &Path, catalog: Option<&Path>) -> Result<Vec<Installation>, String> {
    let mut games = folder::find(root)?;
    // Preserve launcher IDs and canonical titles when a scanned installation is known.
    let known = deduplicate(installed_games());
    for game in &mut games {
        if let Some(metadata) = known
            .iter()
            .find(|item| same_file::is_same_file(&item.directory, &game.directory).unwrap_or(false))
        {
            game.store = metadata.store;
            game.store_id = metadata.store_id.clone();
            game.title = metadata.title.clone();
            game.proton_prefix = metadata.proton_prefix.clone();
            if metadata.executable.is_some() {
                game.executable = metadata.executable.clone();
            }
        }
    }
    complete_discovery(games, catalog)
}
fn deduplicate(games: Vec<Installation>) -> Vec<Installation> {
    let mut result: Vec<Installation> = Vec::new();
    let mut identifiers = HashSet::new();
    for mut game in games {
        let Ok(directory) = game.directory.canonicalize() else {
            continue;
        };
        if !directory.is_dir() {
            continue;
        }
        let new_identifier = identifiers.insert((game.store, game.store_id.clone()));
        game.directory = directory;
        if let Some(existing) = result
            .iter_mut()
            .find(|item| same_file::is_same_file(&item.directory, &game.directory).unwrap_or(false))
        {
            if existing.executable.is_none() {
                existing.executable = game.executable;
            }
            if existing.proton_prefix.is_none() {
                existing.proton_prefix = game.proton_prefix;
            }
            existing.candidates.extend(game.candidates);
            existing.candidates.sort();
            existing.candidates.dedup();
        } else if new_identifier {
            result.push(game);
        }
    }
    result
}

fn steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(windows)]
    {
        roots.extend(windows::steam_roots());
        if let Some(program_files) = env::var_os("ProgramFiles(x86)") {
            roots.push(PathBuf::from(program_files).join("Steam"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(data) = env::var_os("XDG_DATA_HOME") {
            roots.push(PathBuf::from(data).join("Steam"));
        }
        if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
            roots.extend([
                home.join(".local/share/Steam"),
                home.join(".steam/steam"),
                home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
            ]);
        }
    }
    roots
}

fn read_small(path: &Path, limit: u64) -> io::Result<String> {
    use io::Read;
    let mut text = String::new();
    let file = fs::File::open(path)?;
    file.take(limit + 1).read_to_string(&mut text)?;
    if text.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "manifest exceeds size limit",
        ));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_resolves_proton_save_and_local_catalog_overrides_it() {
        let temp = tempfile::tempdir().unwrap();
        let steam = temp.path().join("steamapps");
        let install = steam.join("common/Anyway");
        let saves =
            steam.join("compatdata/866510/pfx/drive_c/users/steamuser/AppData/Local/anyway");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&saves).unwrap();
        fs::write(
            steam.join("appmanifest_866510.acf"),
            r#""AppState" { "appid" "866510" "name" "!Anyway!" "installdir" "Anyway" }"#,
        )
        .unwrap();

        let games = steam::find(&[temp.path().to_owned()]);
        let discovered = complete_discovery(games.clone(), None).unwrap();
        let candidates = &discovered[0].candidates;
        assert_eq!(candidates.len(), 1);
        assert!(same_file::is_same_file(&candidates[0], &saves).unwrap());

        let local = temp.path().join("ludusavi.yaml");
        fs::write(&local, "{}").unwrap();
        let discovered = complete_discovery(games.clone(), Some(&local)).unwrap();
        assert!(discovered[0].candidates.is_empty());

        fs::write(&local, "[").unwrap();
        let error = complete_discovery(games, Some(&local)).unwrap_err();
        assert!(error.contains("ludusavi.yaml"));
    }

    #[test]
    fn duplicate_launcher_entries_merge_save_locations() {
        let directory = tempfile::tempdir().unwrap();
        let game = Installation {
            store: "steam",
            store_id: "42".into(),
            title: "Game".into(),
            directory: directory.path().into(),
            executable: None,
            proton_prefix: None,
            candidates: vec![directory.path().join("first")],
        };
        let duplicate = Installation {
            candidates: vec![directory.path().join("second")],
            ..game.clone()
        };
        let games = deduplicate(vec![game, duplicate]);
        assert_eq!(games.len(), 1);
        assert_eq!(
            games[0].candidates,
            vec![
                directory.path().join("first"),
                directory.path().join("second")
            ]
        );
    }

    #[test]
    fn catalog_keeps_save_locations_from_both_launcher_rules() {
        let directory = tempfile::tempdir().unwrap();
        let install = directory.path().join("game");
        fs::create_dir_all(install.join("steam-saves")).unwrap();
        fs::create_dir_all(install.join("gog-saves")).unwrap();
        let catalog = directory.path().join("catalog.yaml");
        fs::write(
            &catalog,
            r#"
Game:
  steam: { id: 42 }
  gog: { id: 73 }
  files:
    <base>/steam-saves:
      tags: [save]
      when: [{store: steam}]
    <base>/gog-saves:
      tags: [save]
      when: [{store: gog}]
"#,
        )
        .unwrap();
        let steam = Installation {
            store: "steam",
            store_id: "42".into(),
            title: "Game".into(),
            directory: install.clone(),
            executable: None,
            proton_prefix: None,
            candidates: vec![],
        };
        let gog = Installation {
            store: "gog",
            store_id: "73".into(),
            ..steam.clone()
        };
        let mut installations = vec![steam, gog];
        catalog::suggest(&catalog, &mut installations).unwrap();
        let games = deduplicate(installations);
        assert_eq!(games.len(), 1);
        assert_eq!(
            games[0].candidates,
            vec![install.join("gog-saves"), install.join("steam-saves")]
        );
    }

    #[cfg(windows)]
    #[test]
    fn duplicate_installations_with_different_path_case() {
        let directory = tempfile::tempdir().unwrap();
        let game_directory = directory.path().join("GameFolder");
        fs::create_dir(&game_directory).unwrap();
        let alternate = directory.path().join("gamefolder");
        let steam = Installation {
            store: "steam",
            store_id: "1".into(),
            title: "Game".into(),
            directory: game_directory,
            executable: None,
            proton_prefix: None,
            candidates: vec![],
        };
        let epic = Installation {
            store: "epic",
            store_id: "game".into(),
            directory: alternate,
            ..steam.clone()
        };
        assert_eq!(deduplicate(vec![steam, epic]).len(), 1);
    }

    #[test]
    fn duplicate_installations_preserve_executable_from_another_launcher() {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("game.exe");
        fs::write(&executable, b"test").unwrap();
        let steam = Installation {
            store: "steam",
            store_id: "1".into(),
            title: "Game".into(),
            directory: directory.path().into(),
            executable: None,
            proton_prefix: None,
            candidates: vec![],
        };
        let epic = Installation {
            store: "epic",
            store_id: "game".into(),
            executable: Some(executable.clone()),
            candidates: vec![directory.path().join("saves")],
            ..steam.clone()
        };
        let games = deduplicate(vec![steam, epic]);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].executable.as_ref(), Some(&executable));
        assert_eq!(games[0].candidates, vec![directory.path().join("saves")]);
    }
}
