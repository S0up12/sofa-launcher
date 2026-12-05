//! Xbox app / GDK games: packages in the Xbox games folders (`<game>\Content\appxmanifest.xml`)
//! that are registered for this user, launched as `shell:AppsFolder\<family>!<app>`.

use std::path::PathBuf;

use super::folders::is_xbox_package;
use super::model::{Game, Launch, Source};
use super::registry::{Hive, subkeys};
use super::scan::StoreScan;

/// One sub-key per package registered for the current user, named by full package name.
const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

/// Every registered Xbox package under `roots` (see [`super::folders::game_roots`]).
pub fn scan(roots: &[PathBuf]) -> StoreScan {
    let mut out = StoreScan::default();
    let packages = subkeys(Hive::CurrentUser, PACKAGES).unwrap_or_default();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue; // reported by the folder scanner
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !is_xbox_package(&dir) {
                continue;
            }
            let manifest = dir.join("Content").join("appxmanifest.xml");
            let parsed = std::fs::read_to_string(&manifest)
                .ok()
                .and_then(|xml| parse_manifest(&xml));
            let Some((name, app)) = parsed else {
                out.errors
                    .push(format!("{}: unreadable manifest", manifest.display()));
                continue;
            };
            // Not registered: copied in, or installed for another user.
            let Some(family) = family_name(&packages, &name) else {
                continue;
            };
            let mut game = Game::new(
                format!("xbox:{family}"),
                entry.file_name().to_string_lossy().into_owned(),
                Source::Xbox,
                Launch::Uri {
                    uri: format!(r"shell:AppsFolder\{family}!{app}"),
                },
            );
            game.installed = true;
            game.install_dir = Some(dir);
            out.games.push(game);
        }
    }
    out
}

/// `(Identity Name, first Application Id)` from an `appxmanifest.xml`.
pub fn parse_manifest(xml: &str) -> Option<(String, String)> {
    let name = attr(tag(xml, "Identity")?, "Name")?;
    let app = attr(tag(xml, "Application")?, "Id")?;
    Some((name.to_owned(), app.to_owned()))
}

/// Package family name (`<name>_<publisherId>`) of the registered package called `name`.
/// Full names are `<name>_<version>_<arch>_<resourceId>_<publisherId>`; names have no `_`.
pub fn family_name(packages: &[String], name: &str) -> Option<String> {
    packages.iter().find_map(|full| {
        let rest = full.get(name.len()..)?.strip_prefix('_')?;
        if !full[..name.len()].eq_ignore_ascii_case(name) {
            return None;
        }
        let publisher = rest.rsplit('_').next().filter(|p| !p.is_empty())?;
        Some(format!("{name}_{publisher}"))
    })
}

/// The opening tag `<name ...>` (attributes included).
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}");
    xml.match_indices(&open).find_map(|(i, _)| {
        let rest = &xml[i + open.len()..];
        rest.starts_with(char::is_whitespace)
            .then(|| &rest[..rest.find('>').unwrap_or(rest.len())])
    })
}

/// `name="value"` inside a tag, not matching e.g. `DisplayName` for `Name`.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    tag.match_indices(&key).find_map(|(i, _)| {
        tag[..i].ends_with(char::is_whitespace).then(|| {
            let value = &tag[i + key.len()..];
            &value[..value.find('"').unwrap_or(value.len())]
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<?xml version="1.0"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10">
  <Identity Name="Microsoft.MinecraftUWP" Publisher="CN=Microsoft Corporation" Version="1.26.6501.0" ProcessorArchitecture="x64" />
  <Properties><DisplayName>Minecraft for Windows</DisplayName></Properties>
  <Applications>
    <Application Id="Game" Executable="gamelaunchhelper.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="Minecraft for Windows" />
    </Application>
  </Applications>
</Package>"#;

    #[test]
    fn reads_identity_and_app_id() {
        assert_eq!(
            parse_manifest(MANIFEST),
            Some(("Microsoft.MinecraftUWP".into(), "Game".into()))
        );
        assert_eq!(parse_manifest("<Package />"), None);
    }

    #[test]
    fn family_name_from_full_name() {
        let packages = [
            "Microsoft.MinecraftUWPBeta_1.0.0.0_x64__aaaa".to_owned(),
            "Microsoft.MinecraftUWP_1.26.6501.0_x64__8wekyb3d8bbwe".to_owned(),
        ];
        assert_eq!(
            family_name(&packages, "Microsoft.MinecraftUWP").as_deref(),
            Some("Microsoft.MinecraftUWP_8wekyb3d8bbwe")
        );
        assert_eq!(family_name(&packages, "Other.Game"), None);
    }
}
