//! Optional modules, switched on in a user-supplied `modules.toml`.
//!
//! Without the file OptiVNC is a plain VNC and SFTP client. A module is
//! active only when the program was built with it *and* the file turns it
//! on. See `docs/MODULES.md`.

use serde::Deserialize;
use std::path::Path;

/// The file name, in the folder that holds OptiVNC's other settings.
pub const MODULES_FILE: &str = "modules.toml";

/// What `modules.toml` asks for. Everything is off unless the file says so.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Modules {
    /// Macro recording, playback and editing.
    #[serde(default)]
    pub macros: bool,
    /// The MCP server (`optivnc mcp`), which lets an AI assistant use
    /// OptiVNC.
    #[serde(default)]
    pub mcp: McpSettings,
}

/// The `[mcp]` table: what an assistant connected through `optivnc mcp`
/// may do. Everything is off unless the file says so.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpSettings {
    /// Whether `optivnc mcp` runs at all. Alone it only lets the assistant
    /// read the list of saved hosts.
    #[serde(default)]
    pub enabled: bool,
    /// Let the assistant connect to a saved host with its stored password
    /// and look at the screen. It cannot send input.
    #[serde(default)]
    pub view_screens: bool,
    /// Let the assistant click, type and press keys on a saved host.
    #[serde(default)]
    pub send_input: bool,
    /// Let the assistant run the macros in the `macros` folder on a saved
    /// host. Also needs the macro module (`macros = true`, built in).
    #[serde(default)]
    pub run_macros: bool,
    /// Let the assistant read the macros in the `macros` folder, add new
    /// ones and replace existing ones. Also needs the macro module.
    #[serde(default)]
    pub edit_macros: bool,
    /// Let the assistant list folders, read text files and download files
    /// from a saved host over SFTP.
    #[serde(default)]
    pub read_files: bool,
    /// Let the assistant upload files to a saved host over SFTP. Existing
    /// files are never replaced.
    #[serde(default)]
    pub write_files: bool,
}

impl Modules {
    /// Parse the text of a modules file. Unknown keys are errors, so a
    /// misspelled module is reported instead of staying off silently.
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|error| error.to_string())
    }

    /// Read `path`. A missing file means no modules.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
        }
    }

    /// Whether macros are both asked for and part of this build.
    pub fn macros_active(&self) -> bool {
        self.macros && cfg!(feature = "macros")
    }

    /// A module the file asks for that this build does not contain.
    pub fn unavailable(&self) -> Option<String> {
        (self.macros && !cfg!(feature = "macros")).then(|| {
            "modules.toml turns on macros, but this copy of OptiVNC was built without them."
                .to_string()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_on_without_a_file_or_with_an_empty_one() {
        let dir = std::env::temp_dir().join(format!("optivnc_modules_{}", std::process::id()));
        assert_eq!(
            Modules::load(&dir.join(MODULES_FILE)),
            Ok(Modules::default())
        );
        assert_eq!(Modules::parse(""), Ok(Modules::default()));
        assert!(!Modules::default().macros_active());
        assert_eq!(Modules::default().unavailable(), None);
    }

    #[test]
    fn a_module_is_active_only_when_asked_for_and_built_in() {
        let on = Modules::parse("macros = true").unwrap();
        assert!(on.macros);
        assert_eq!(on.macros_active(), cfg!(feature = "macros"));
        assert_eq!(on.unavailable().is_some(), !cfg!(feature = "macros"));
        assert!(!Modules::parse("macros = false").unwrap().macros_active());
    }

    #[test]
    fn mcp_is_off_until_enabled_and_each_permission_is_separate() {
        assert_eq!(Modules::parse("macros = true").unwrap().mcp, McpSettings::default());
        let listing = Modules::parse("[mcp]\nenabled = true").unwrap().mcp;
        assert!(listing.enabled && !listing.view_screens);
        let viewing = Modules::parse("[mcp]\nenabled = true\nview_screens = true").unwrap();
        assert!(viewing.mcp.view_screens && !viewing.macros);
        let acting = Modules::parse("[mcp]\nenabled = true\nsend_input = true").unwrap().mcp;
        assert!(acting.send_input && !acting.view_screens && !acting.run_macros);
        assert!(Modules::parse("[mcp]\nrun_macros = true").unwrap().mcp.run_macros);
        let editing = Modules::parse("[mcp]\nedit_macros = true").unwrap().mcp;
        assert!(editing.edit_macros && !editing.run_macros && !editing.send_input);
        let reading = Modules::parse("[mcp]\nread_files = true").unwrap().mcp;
        assert!(reading.read_files && !reading.write_files);
        assert!(Modules::parse("[mcp]\nwrite_files = true").unwrap().mcp.write_files);
        assert!(Modules::parse("[mcp]\nenabled = true\ndelete_files = true").is_err());
        assert!(Modules::parse("mcp = true").is_err());
    }

    #[test]
    fn a_misspelled_or_mistyped_module_is_an_error() {
        assert!(
            Modules::parse("macro = true")
                .unwrap_err()
                .contains("macro")
        );
        assert!(Modules::parse("macros = \"yes\"").is_err());
    }

    #[test]
    fn an_invalid_file_is_reported_with_its_path() {
        let dir = std::env::temp_dir().join(format!("optivnc_modules_bad_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(MODULES_FILE);
        std::fs::write(&path, "macros = maybe").unwrap();
        assert!(Modules::load(&path).unwrap_err().contains(MODULES_FILE));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
