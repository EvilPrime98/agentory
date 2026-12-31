//! Monochrome SVG icons (`assets/icons/*.svg`). Colour comes from the element's `text_color`,
//! like `currentColor`.

use gpui::{Pixels, Styled, Svg, svg};

macro_rules! icons {
    ($($variant:ident => $file:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon {
            $($variant),+
        }

        impl Icon {
            #[cfg(test)]
            pub const ALL: &'static [Icon] = &[$(Icon::$variant),+];

            pub fn path(self) -> &'static str {
                match self {
                    $(Icon::$variant => concat!("icons/", $file, ".svg")),+
                }
            }
        }
    };
}

icons! {
    Agent => "agent",
    Arc => "arc",
    ArrowUp => "arrow-up",
    Branch => "branch",
    Building => "building",
    Burger => "burger",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronRight => "chevron-right",
    Close => "close",
    Download => "download",
    Eye => "eye",
    EyeOff => "eye-off",
    File => "file",
    Focus => "focus",
    Folder => "folder",
    FolderPlus => "folder-plus",
    Gear => "gear",
    Github => "github",
    Globe => "globe",
    Graph => "graph",
    Heart => "heart",
    Lock => "lock",
    LockOpen => "lock-open",
    History => "history",
    Mic => "mic",
    Minus => "minus",
    Pencil => "pencil",
    Play => "play",
    Plus => "plus",
    Puzzle => "puzzle",
    Rows => "rows",
    Search => "search",
    Spinner => "spinner",
    Refresh => "refresh",
    Sync => "sync",
    Terminal => "terminal",
    Trash => "trash",
    Undo => "undo",
    User => "user",
    Warning => "warning",
    Workflow => "workflow",
    WinMinimize => "win-minimize",
    WinMaximize => "win-maximize",
    WinRestore => "win-restore",
}

/// A square icon of `size` px.
pub fn icon(icon: Icon, size: impl Into<Pixels>) -> Svg {
    let size = size.into();
    svg().path(icon.path()).size(size).flex_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;
    use gpui::AssetSource;

    #[test]
    fn every_icon_asset_is_embedded() {
        for i in Icon::ALL {
            assert!(
                Assets.load(i.path()).unwrap().is_some(),
                "missing {}",
                i.path()
            );
        }
    }
}
