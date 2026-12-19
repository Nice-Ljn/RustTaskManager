use super::*;
use crate::model::Applications;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ProcessSelection {
    pub(super) id: ProcessId,
    pub(super) application: bool,
}

pub(super) struct ProcessActivated;

impl gpui::EventEmitter<ProcessActivated> for TableState<Processes> {}

pub(super) struct Processes {
    columns: [Column; 7],
    pub(super) items: Vec<Process>,
    pub(super) visible: Vec<Row>,
    pub(super) applications: Applications,
    pub(super) query: String,
    pub(super) sort: (usize, ColumnSort),
    selected: Option<ProcessSelection>,
    pub(super) group_filter: Option<Group>,
    pub(super) icons: ProcessIcons,
}

const PROCESS_COLUMNS: [ProcessColumn; 7] = [
    ProcessColumn::Name,
    ProcessColumn::Pid,
    ProcessColumn::Cpu,
    ProcessColumn::Memory,
    ProcessColumn::Disk,
    ProcessColumn::Network,
    ProcessColumn::Gpu,
];

impl Processes {
    pub(super) fn new() -> Self {
        let column = |key, name, width| Column::new(key, name).sortable().width(px(width));
        Self {
            columns: [
                column("name", text("名称"), 300.).ascending(),
                column("pid", "PID", 75.).text_right(),
                column("cpu", "CPU", 78.).text_right(),
                column("memory", text("内存"), 112.).text_right(),
                column("disk", text("磁盘"), 112.).text_right(),
                column("network", text("网络"), 112.).text_right(),
                column("gpu", "GPU", 78.).text_right(),
            ],
            items: Vec::new(),
            visible: Vec::new(),
            applications: Applications::default(),
            query: String::new(),
            sort: (0, ColumnSort::Ascending),
            selected: None,
            group_filter: None,
            icons: ProcessIcons::default(),
        }
    }

    pub(super) fn process_at(&self, row: usize) -> Option<&Process> {
        match *self.visible.get(row)? {
            Row::Application(index) => self.applications.items.get(index).map(|a| &a.summary),
            Row::Process(index) | Row::Child(index) => self.items.get(index),
            _ => None,
        }
    }

    fn selection_at(&self, row: usize) -> Option<ProcessSelection> {
        Some(ProcessSelection {
            id: self.process_at(row)?.id,
            application: matches!(self.visible.get(row), Some(Row::Application(_))),
        })
    }

    pub(super) fn select_row(&mut self, row: usize) {
        self.selected = self.selection_at(row);
    }

    pub(super) fn selected_row(&self) -> Option<usize> {
        let selected = self.selected?;
        (0..self.visible.len()).find(|&row| self.selection_at(row) == Some(selected))
    }

    pub(super) fn selected_process(&self) -> Option<&Process> {
        self.process_at(self.selected_row()?)
    }

    pub(super) fn selected_application(&self) -> bool {
        self.selected.is_some_and(|selected| selected.application)
    }

    pub(super) fn selected_ids(&self) -> Vec<ProcessId> {
        self.selected_members().iter().map(|p| p.id).collect()
    }
    pub(super) fn selected_members(&self) -> Vec<&Process> {
        match self.selected_row().and_then(|row| self.visible.get(row)) {
            Some(Row::Application(index)) => self.applications.items[*index]
                .members
                .iter()
                .map(|&index| &self.items[index])
                .collect(),
            Some(Row::Process(index) | Row::Child(index)) => vec![&self.items[*index]],
            _ => Vec::new(),
        }
    }

    pub(super) fn sync_selection(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>) {
        match table.delegate().selected_row() {
            Some(row) if table.selected_row() != Some(row) => table.set_selected_row(row, cx),
            Some(row) => cx.emit(TableEvent::SelectRow(row)),
            None => table.clear_selection(cx),
        }
    }

    pub(super) fn rebuild(&mut self) {
        let selected_application = self
            .selected
            .filter(|selected| selected.application)
            .filter(|selected| {
                !self
                    .items
                    .iter()
                    .any(|p| p.id.pid == selected.id.pid && p.id != selected.id)
            })
            .and_then(|selected| {
                self.applications
                    .items
                    .iter()
                    .find(|app| app.summary.id == selected.id)
            })
            .and_then(|app| Self::application_identity(&app.summary))
            .map(|(key, session)| (key.to_owned(), session));
        let sort = Sort {
            column: PROCESS_COLUMNS[self.sort.0],
            descending: self.sort.1 == ColumnSort::Descending,
            disk_percent: false,
        };
        // Resolve ownership against the complete snapshot before filtering roots.
        // A renderer remains part of its application even when classified Background.
        self.applications.rebuild(
            &mut self.visible,
            &self.items,
            sort,
            &self.query,
            false,
            &[false; 3],
        );
        let mut keep_root = false;
        self.visible.retain(|row| {
            let root = match *row {
                Row::Application(index) => &self.applications.items[index].summary,
                Row::Process(index) => &self.items[index],
                Row::Child(_) => return keep_root,
                _ => return false,
            };
            keep_root = self.group_filter.is_none_or(|group| root.group == group);
            keep_root
        });
        let same_application = |p: &Process| {
            selected_application.as_ref().is_some_and(|(key, session)| {
                Self::application_identity(p) == Some((key.as_str(), *session))
            })
        };
        let selected = self.selected_row().or_else(|| {
            let selected = self.selected?;
            // Collapsing a selected member returns to its group. A one-member
            // application can also become a plain process after a refresh.
            self.visible.iter().position(|row| match *row {
                Row::Application(index) => {
                    let app = &self.applications.items[index];
                    same_application(&app.summary)
                        || app
                            .members
                            .iter()
                            .any(|&member| self.items[member].id == selected.id)
                }
                Row::Process(index) => {
                    let p = &self.items[index];
                    p.id == selected.id || (p.group == Group::App && same_application(p))
                }
                _ => false,
            })
        });
        if let Some(row) = selected.or_else(|| (!self.visible.is_empty()).then_some(0)) {
            self.select_row(row);
        } else {
            self.selected = None;
        }
    }

    fn application_identity(process: &Process) -> Option<(&str, u32)> {
        process
            .application
            .as_deref()
            .filter(|key| !key.is_empty() && !key.contains(['\\', '/']) && !process.desktop_shell)
            .zip(process.session)
    }

    pub(super) fn toggle_application(&mut self, id: ProcessId) {
        if !self.query.is_empty()
            || !self
                .applications
                .items
                .iter()
                .any(|app| app.summary.id == id && app.members.len() > 1)
        {
            return;
        }
        if !self.applications.expanded.remove(&id) {
            self.applications.expanded.insert(id);
        }
        self.rebuild();
    }
}

impl TableDelegate for Processes {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.visible.len()
    }

    fn column(&self, index: usize, _: &App) -> &Column {
        &self.columns[index]
    }

    fn render_tr(
        &mut self,
        row: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(("row", row))
            .on_click(cx.listener(move |table, _, _, cx| {
                if table.delegate().process_at(row).is_some() {
                    // Selection events also come from sampling, sorting and filtering.
                    // Only an explicit row activation should reopen a closed sidebar.
                    cx.emit(ProcessActivated);
                }
            }))
    }

    fn perform_sort(
        &mut self,
        index: usize,
        sort: ColumnSort,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.sort = (index, sort);
        self.rebuild();
        cx.defer_in(window, |table, _, cx| Self::sync_selection(table, cx));
        cx.notify();
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let record = self.visible[row];
        let application = match record {
            Row::Application(index) => Some(&self.applications.items[index]),
            _ => None,
        };
        let process = match record {
            Row::Application(index) => &self.applications.items[index].summary,
            Row::Process(index) | Row::Child(index) => &self.items[index],
            _ => unreachable!("process table contains only application and process rows"),
        };
        let process_icon = (column == 0).then(|| self.icons.get(process)).flatten();
        let id = process.id;
        let searching = !self.query.is_empty();
        let expanded = searching || self.applications.expanded.contains(&id);
        let value = match column {
            0 => application.map_or_else(
                || process.label().to_owned(),
                |app| format!("{} ({})", process.label(), app.members.len()),
            ),
            1 if application.is_some() => "—".into(),
            1 => process.id.pid.to_string(),
            2 => percentage(process.cpu),
            3 => bytes(process.memory, false),
            4 => bytes(process.disk, true),
            5 => bytes(process.network, true),
            _ => percentage(process.gpu),
        };
        let heat = match column {
            2 => process.cpu,
            6 => process.gpu,
            4 => process.disk_activity,
            _ => None,
        }
        .unwrap_or_default();
        div()
            .w_full()
            .min_w_0()
            .h_full()
            .h_flex()
            .gap_2()
            .when(column == 0, |d| {
                d.when(matches!(record, Row::Child(_)), |d| d.pl(px(24.)))
                    .child(application.map_or_else(
                        || div().w(px(16.)).flex_shrink_0().into_any_element(),
                        |_| {
                            div()
                                .id(("expand-application", row))
                                .size(px(16.))
                                .flex_shrink_0()
                                .h_flex()
                                .justify_center()
                                .rounded_sm()
                                .when(!searching, |d| {
                                    d.cursor_pointer().hover(|d| d.bg(cx.theme().muted))
                                })
                                .child(
                                    Icon::new(if expanded {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .size(px(14.)),
                                )
                                .on_click(cx.listener(move |table, _, _, cx| {
                                    cx.stop_propagation();
                                    table.delegate_mut().toggle_application(id);
                                    Self::sync_selection(table, cx);
                                    cx.notify();
                                }))
                                .into_any_element()
                        },
                    ))
                    .child(process_icon.map_or_else(
                        || {
                            Icon::new(IconName::PanelBottom)
                                .small()
                                .text_color(rgb(0x3483be))
                                .into_any_element()
                        },
                        |image| img(image).size(px(16.)).flex_shrink_0().into_any_element(),
                    ))
            })
            .when(heat > 0.1, |d| {
                d.bg(Hsla::from(rgb(0xe7a338)).opacity((heat as f32 / 100.).sqrt().min(0.42)))
            })
            .child(clipped(("process-cell", row * 7 + column), value))
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let message = if self.query.is_empty() {
            label(
                "等待进程数据",
                "等待處理程序資料",
                "Waiting for process data",
            )
        } else {
            label(
                "没有匹配的进程",
                "沒有相符的處理程序",
                "No matching processes",
            )
        };
        div()
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .child(message)
    }
}
