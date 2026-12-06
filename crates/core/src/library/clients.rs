//! The store clients themselves: where each is installed and how to open its window. Found
//! through Windows' registry and the stores' default folders, so nothing the shell sends or
//! `library.json` holds decides what is started.

use std::path::{Path, PathBuf};

use super::model::Launch;
use super::registry::{self, Hive};
use super::{battlenet, steam};
use crate::ipc::Launcher;

/// An installed store client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    /// Its windows belong to programs in this folder (often a helper in a subfolder)...
    pub dir: PathBuf,
    /// ...but not in this one under it, which holds games.
    pub games: Option<&'static str>,
    /// Opens its window, also when it already runs in the tray.
    pub open: Launch,
}

/// Every client sofa can open, in the order shown.
const ALL: [Launcher; 8] = [
    Launcher::Steam,
    Launcher::Epic,
    Launcher::Xbox,
    Launcher::Gog,
    Launcher::Ea,
    Launcher::Ubisoft,
    Launcher::Rockstar,
    Launcher::Battlenet,
];

/// The store clients on this PC.
pub fn installed() -> Vec<Launcher> {
    ALL.into_iter().filter(|&l| find(l).is_some()).collect()
}

/// Where `launcher` is installed; `None` if it is not.
pub fn find(launcher: Launcher) -> Option<Client> {
    let machine = |key: &str, value: &str| {
        registry::read_string(Hive::LocalMachine, key, value).filter(|v| !v.trim().is_empty())
    };
    match launcher {
        Launcher::Steam => {
            let exe = steam::find_root()?.join("steam.exe");
            client(exe, 1, Some("steamapps"), &["steam://open/main"])
        }
        Launcher::Epic => {
            let command = machine(
                r"SOFTWARE\Classes\com.epicgames.launcher\shell\open\command",
                "",
            )?;
            epic(&command).and_then(|exe| client(exe, 4, None, &[]))
        }
        Launcher::Xbox => xbox(&registry::subkeys(Hive::CurrentUser, PACKAGES)?).and_then(|name| {
            let root = registry::read_string(
                Hive::CurrentUser,
                &format!(r"{PACKAGES}\{name}"),
                "PackageRootFolder",
            )?;
            Some(Client {
                dir: root.into(),
                games: None,
                open: Launch::Uri {
                    uri: XBOX_APP.into(),
                },
            })
        }),
        Launcher::Gog => {
            let dir = machine(r"SOFTWARE\WOW6432Node\GOG.com\GalaxyClient\paths", "client")?;
            client(Path::new(&dir).join("GalaxyClient.exe"), 1, None, &[])
        }
        // Its default folder.
        Launcher::Ea => client(
            PathBuf::from(r"C:\Program Files\Electronic Arts\EA Desktop\EA Desktop\EALauncher.exe"),
            1,
            None,
            &[],
        ),
        Launcher::Ubisoft => {
            let dir = machine(r"SOFTWARE\WOW6432Node\Ubisoft\Launcher", "InstallDir")?;
            client(
                Path::new(&dir).join("UbisoftConnect.exe"),
                1,
                Some("games"),
                &[],
            )
        }
        Launcher::Rockstar => {
            let dir = machine(
                r"SOFTWARE\WOW6432Node\Rockstar Games\Launcher",
                "InstallFolder",
            )?;
            client(Path::new(&dir).join("Launcher.exe"), 1, None, &[])
        }
        Launcher::Battlenet => client(
            battlenet::client_exe(&registry::installed_programs())?,
            1,
            None,
            &[],
        ),
    }
}

/// The client started by `exe`, `up` folders below its install folder (1: directly in it).
fn client(exe: PathBuf, up: usize, games: Option<&'static str>, args: &[&str]) -> Option<Client> {
    if !exe.is_file() {
        return None;
    }
    Some(Client {
        dir: exe.ancestors().nth(up)?.to_path_buf(),
        games,
        open: Launch::Exe {
            path: exe,
            args: args.iter().map(|&a| a.to_owned()).collect(),
            working_dir: None,
        },
    })
}

/// The packages of the current user.
const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
const XBOX_APP: &str = r"shell:AppsFolder\Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.App";

/// The Xbox app among package full names (`<name>_<version>_<arch>_<resource>_<publisher>`),
/// not its language or scale packages.
fn xbox(packages: &[String]) -> Option<&String> {
    packages
        .iter()
        .find(|p| p.starts_with("Microsoft.GamingApp_") && p.ends_with("__8wekyb3d8bbwe"))
}

/// The Epic launcher's executable from its URI handler's command.
fn epic(command: &str) -> Option<PathBuf> {
    let exe = PathBuf::from(registry::split_command(command).0);
    exe.file_name()?
        .eq_ignore_ascii_case("EpicGamesLauncher.exe")
        .then_some(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_folder_is_above_its_executable() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Launcher");
        let bin = root.join(r"Portal\Binaries\Win64");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("EpicGamesLauncher.exe");
        assert_eq!(client(exe.clone(), 4, None, &[]), None, "not installed");
        std::fs::write(&exe, "").unwrap();
        assert_eq!(client(exe, 4, None, &[]).unwrap().dir, root);
    }

    #[test]
    fn epic_comes_from_its_uri_handler() {
        let exe = r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe";
        assert_eq!(epic(&format!(r#""{exe}" %1"#)), Some(exe.into()));
        assert_eq!(epic(r#""C:\Windows\System32\cmd.exe" %1"#), None);
    }

    #[test]
    fn xbox_app_package_is_picked() {
        let names = [
            "Microsoft.GamingApp_2610.1.0.0_neutral_split.scale-125_8wekyb3d8bbwe",
            "Microsoft.GamingAppOther_1.0.0.0_x64__8wekyb3d8bbwe",
            "Microsoft.GamingApp_2610.1.0.0_x64__8wekyb3d8bbwe",
        ]
        .map(str::to_owned);
        assert_eq!(xbox(&names), Some(&names[2]));
        assert_eq!(xbox(&names[..2]), None);
    }

    /// `cargo test -p sofa-core -- --ignored --nocapture clients_here`
    #[test]
    #[ignore = "looks at this PC"]
    fn clients_here() {
        for l in ALL {
            println!("{l:?}: {:?}", find(l));
        }
    }
}
