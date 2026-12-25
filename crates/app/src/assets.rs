//! The icons that the app draws, besides the components' own.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(
    Extra,
    [
        Table,
        Table2,
        Database,
        GitCompare,
        GitCommitHorizontal,
        GitBranch,
        Clock,
        Waypoints,
        Workflow,
        Activity,
        HeartPulse,
        CircleQuestionMark,
        ListOrdered,
        KeyRound,
        FilePlus,
        Trash,
        Pencil,
        Zap,
        Hash,
        Command,
        FileCode,
        Plug,
        Unplug,
        Rows3,
        Columns3,
        ArrowUpNarrowWide,
        ArrowDownWideNarrow,
        MoveUp,
        MoveDown,
        CircleDot,
        Type,
        ListTree,
        FileUp,
        ListChecks,
        Tag,
        ArrowLeftRight,
        Download,
        Pin,
    ]
);

/// The default component icons and the extra ones.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match Extra.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = Extra.list(path)?;
        all.extend(Assets.list(path)?);
        all.sort();
        all.dedup();
        Ok(all)
    }
}
