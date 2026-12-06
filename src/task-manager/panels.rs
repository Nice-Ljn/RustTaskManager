pub mod history;
pub mod preferences;
mod registry;
pub mod services;
pub mod sessions;
pub mod startup;
pub mod system_history;

use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum Page {
    #[default]
    Processes,
    Performance,
    History,
    Startup,
    Users,
    Details,
    Services,
    Settings,
}

impl Page {
    pub const ALL: [Self; 8] = [
        Self::Processes,
        Self::Performance,
        Self::History,
        Self::Startup,
        Self::Users,
        Self::Details,
        Self::Services,
        Self::Settings,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Processes => "进程",
            Self::Performance => "性能",
            Self::History => "应用历史记录",
            Self::Startup => "启动应用",
            Self::Users => "用户",
            Self::Details => "详细信息",
            Self::Services => "服务",
            Self::Settings => "设置",
        }
    }

    pub fn nav_label(self) -> &'static str {
        match self {
            Self::History => "应用历史",
            _ => self.title(),
        }
    }

    pub fn uses_table(self) -> bool {
        matches!(
            self,
            Self::History | Self::Startup | Self::Users | Self::Details | Self::Services
        )
    }

    pub fn searchable(self) -> bool {
        self == Self::Processes || self.uses_table()
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

#[derive(Default)]
pub enum PanelData {
    #[default]
    None,
    History(history::Summary),
    Startup(Arc<[startup::Entry]>),
    Users(Vec<sessions::User>),
    Services(Vec<services::Service>),
    Unavailable(Page, i32),
}

impl PanelData {
    pub fn matches(&self, page: Page) -> bool {
        match self {
            Self::History(_) => page == Page::History,
            Self::Startup(_) => page == Page::Startup,
            Self::Users(_) => page == Page::Users,
            Self::Services(_) => page == Page::Services,
            Self::Unavailable(origin, _) => *origin == page,
            Self::None => false,
        }
    }
}
