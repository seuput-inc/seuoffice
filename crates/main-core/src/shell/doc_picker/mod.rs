//! `apps/shell/src/main/doc-picker/` (`doc-asker.ts`, `doc-list.ts`, and the
//! state logic of `doc-picker-window.ts`) with the shapes of
//! `apps/shell/src/shared/doc-picker-api.ts`. The window itself (Electron's
//! `BrowserWindow`) is the shell's; what decides which documents the picker
//! lists and which ids it hands back is here.

pub mod asker;
pub mod attachable;
pub mod doc_list;
pub mod picker;

use serde_json::Value;

/// `DocItemGroup`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocItemGroup {
    /// the document in the other split pane
    Pane,
    /// an open tab
    Open,
    /// the asker's project
    Project,
    /// the recent list
    Recent,
}

impl_str_enum!(as_str DocItemGroup { Pane => "pane", Open => "open", Project => "project", Recent => "recent" });

str_enum!(
/// `DocItemState`: only `Ok` can be picked
    pub enum DocItemState (as_str) { Ok => "ok", Missing => "missing", Unsaved => "unsaved", Modified => "modified" });

/// `DocListItem`
#[derive(Debug, Clone, PartialEq)]
pub struct DocListItem {
    /// the saved path, or `unsaved:<tab id>`
    pub id: String,
    pub title: String,
    /// the folder, for display; `""` when none
    pub dir: String,
    pub state: DocItemState,
    pub group: DocItemGroup,
}

impl DocListItem {
    pub fn to_json(&self) -> Value {
        sobj! { "id" => &self.id, "title" => &self.title, "dir" => &self.dir, "state" => self.state.as_str(), "group" => self.group.as_str() }
    }
}
