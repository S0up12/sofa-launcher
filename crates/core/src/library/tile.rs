//! [`GameTile`]: the slim view of a [`Game`] the agent sends to the shell.
//!
//! Only what the launcher grid renders; launch commands and install paths stay
//! in the agent. Empty/false fields are left out of the JSON so a big library fits in one
//! pipe line ([`crate::ipc::MAX_LINE`]).

use serde::{Deserialize, Serialize};

use super::model::{About, ArtFit, Game, Source};
use crate::settings::CaseColor;

/// One launcher tile, as sent in [`crate::ipc::ToShell::Library`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameTile {
    pub id: String,
    pub title: String,
    pub source: Source,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub update_pending: bool,
    /// Uninstall is offered (see [`Game::uninstall`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub uninstall: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub favorite: bool,
    /// The user hid this game; the shell shows it only in its "hidden games" view.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// No virtual Xbox pad for this game (see [`Game::uses_direct_pad`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub direct_pad: bool,
    /// The user picked the controller (not automatic).
    #[serde(default, skip_serializing_if = "is_false")]
    pub pad_manual: bool,
    /// Unix seconds of the last launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played: Option<u64>,
    /// Seconds played (sofa sessions plus Steam's own count).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub playtime_secs: u64,
    /// Portrait tile art (local file path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<String>,
    /// Wide background art (local file path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<String>,
    /// Transparent title logo (local file path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// The disc's own print (local file path); none prints the cover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc: Option<String>,
    /// The user's placement of the disc's print.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_fit: Option<ArtFit>,
    /// Square icon for the game list (local file path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The user's case colour; none follows the setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case_color: Option<CaseColor>,
    /// The user's placement of the cover under the case header (no header: it fills).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art_fit: Option<ArtFit>,
    /// The art picker's saved SteamGridDB search; none: the automatic match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art_search: Option<String>,
    /// Store blurb and facts for the details view; none when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<About>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl From<&Game> for GameTile {
    fn from(game: &Game) -> Self {
        let path =
            |p: &Option<std::path::PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
        Self {
            id: game.id.clone(),
            title: game.title.clone(),
            source: game.source,
            installed: game.installed,
            update_pending: game.update_pending,
            uninstall: game.uninstall,
            favorite: game.favorite,
            hidden: game.hidden,
            direct_pad: game.uses_direct_pad(),
            pad_manual: game.direct_pad.is_some(),
            last_played: game.last_played,
            playtime_secs: game.playtime_secs,
            grid: path(&game.art.grid),
            hero: path(&game.art.hero),
            logo: path(&game.art.logo),
            disc: path(&game.art.disc),
            disc_fit: game.art.disc_fit,
            icon: path(&game.art.icon),
            case_color: game.case_color,
            art_fit: game.art_fit,
            art_search: Some(game.art.search.clone()).filter(|s| !s.is_empty()),
            about: game.about.clone().filter(|a| *a != About::default()),
        }
    }
}

impl GameTile {
    /// Tiles for every game, hidden ones included (flagged), in library order.
    pub fn all(games: &[Game]) -> Vec<GameTile> {
        games.iter().map(Self::from).collect()
    }

    /// Tiles for every game the user has not hidden, in library order.
    pub fn visible(games: &[Game]) -> Vec<GameTile> {
        games.iter().filter(|g| !g.hidden).map(Self::from).collect()
    }

    /// The same tile without art paths (the long fields), for an oversized library.
    pub fn without_art(mut self) -> Self {
        self.grid = None;
        self.hero = None;
        self.logo = None;
        self.icon = None;
        self
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::library::{Launch, steam_id};

    fn game(appid: u32) -> Game {
        let mut g = Game::new(
            steam_id(appid),
            format!("Game {appid}"),
            Source::Steam,
            Launch::Uri {
                uri: format!("steam://rungameid/{appid}"),
            },
        );
        g.installed = true;
        g
    }

    #[test]
    fn from_game_copies_view_fields() {
        let mut g = game(620);
        g.favorite = true;
        g.update_pending = true;
        g.last_played = Some(1_700_000_000);
        g.art.grid = Some(PathBuf::from(r"C:\art\620_grid.png"));
        g.art.logo = Some(PathBuf::from(r"C:\art\620_logo.png"));
        let t = GameTile::from(&g);
        assert_eq!(t.id, "steam:620");
        assert_eq!(t.title, "Game 620");
        assert_eq!(t.source, Source::Steam);
        assert!(t.installed && t.favorite && t.update_pending);
        assert_eq!(t.last_played, Some(1_700_000_000));
        assert_eq!(t.grid.as_deref(), Some(r"C:\art\620_grid.png"));
        assert_eq!(t.hero, None);
        assert_eq!(t.logo.as_deref(), Some(r"C:\art\620_logo.png"));
    }

    #[test]
    fn hidden_games_are_skipped() {
        let mut hidden = game(2);
        hidden.hidden = true;
        let tiles = GameTile::visible(&[game(1), hidden.clone(), game(3)]);
        let ids: Vec<&str> = tiles.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["steam:1", "steam:3"]);
        let all = GameTile::all(&[game(1), hidden]);
        assert_eq!(all.len(), 2);
        assert!(!all[0].hidden && all[1].hidden);
        assert!(
            serde_json::to_string(&all[1])
                .unwrap()
                .contains(r#""hidden":true"#)
        );
    }

    #[test]
    fn empty_fields_are_left_out_of_json() {
        let json = serde_json::to_string(&GameTile::from(&game(7))).unwrap();
        assert_eq!(
            json,
            r#"{"id":"steam:7","title":"Game 7","source":"steam","installed":true}"#
        );
        let back: GameTile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, GameTile::from(&game(7)));
    }

    #[test]
    fn without_art_drops_paths() {
        let mut g = game(1);
        g.art.grid = Some(PathBuf::from("a.png"));
        g.art.hero = Some(PathBuf::from("b.png"));
        g.art.logo = Some(PathBuf::from("c.png"));
        g.art.icon = Some(PathBuf::from("d.png"));
        let t = GameTile::from(&g).without_art();
        assert_eq!((t.grid, t.hero, t.logo, t.icon), (None, None, None, None));
    }
}
