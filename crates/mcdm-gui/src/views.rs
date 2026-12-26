use iced::widget::{
    button, checkbox, column, container, pick_list, progress_bar, row, scrollable, slider, space,
    stack, text, text_input, Column, Row,
};
use iced::{Alignment, Border, Color, Element, Length, Padding};
use mcdm_core::capture;
use mcdm_core::models::{DownloadItemView, DownloadKind, DownloadState, FileCategory};

use crate::format::{format_bytes, format_eta, format_percent, format_speed, format_total_or_recv, truncate};
use crate::i18n::{category_label, dict, resolve_lang, state_label, Dict};
use crate::theme::{
    badge_style, card_style, danger_btn_style, ghost_btn_style, nav_btn_style, palette,
    primary_btn_style, prog_bar_style, row_container_style, sidebar_style, state_color,
    surface_bar_style, Palette,
};
use crate::{AddDraft, App, FilterKey, Message, Modal, SettingsDraft, SettingsTab};

pub fn main_view(app: &App) -> Element<'_, Message> {
    let p = palette(app.dark);
    let d = dict(resolve_lang(&app.settings.language));

    let sidebar = sidebar_view(app, p, d);
    let toolbar = toolbar_view(app, p, d);
    let list = download_list_view(app, p, d);
    let status = status_bar_view(app, p, d);

    let right = column![toolbar, list, status]
        .width(Length::Fill)
        .height(Length::Fill);

    let base: Element<'_, Message> = row![sidebar, right]
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    match &app.modal {
        Modal::None => base,
        Modal::AddDownload(draft) => overlay(base, add_modal(draft, p, d)),
        Modal::Settings(draft) => overlay(base, settings_modal(draft, p, d)),
        Modal::ExtensionWizard => overlay(base, wizard_modal(app, p, d)),
        Modal::ClipboardPrompt {
            urls,
            prefer_video,
            stop_watching,
        } => overlay(base, clipboard_modal(urls, *prefer_video, *stop_watching, p, d)),
    }
}

fn overlay<'a>(base: Element<'a, Message>, card: Element<'a, Message>) -> Element<'a, Message> {
    let backdrop = container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(|_| container::Style {
            background: Some(Color::from_rgba(0.0, 0.0, 0.0, 0.55).into()),
            ..Default::default()
        });
    stack![base, backdrop].into()
}

fn sidebar_view<'a>(app: &'a App, p: Palette, d: &'static Dict) -> Element<'a, Message> {
    let items = &app.snapshot.items;
    let count_all = items.len();
    let count_active = items
        .iter()
        .filter(|i| matches!(i.state, DownloadState::Downloading | DownloadState::Probing | DownloadState::Queued))
        .count();
    let count_done = items
        .iter()
        .filter(|i| i.state == DownloadState::Completed)
        .count();

    let badge = container(text("v").size(16).color(Color::WHITE))
        .width(34)
        .height(34)
        .center_x(34)
        .center_y(34)
        .style(move |_| container::Style {
            background: Some(p.accent.into()),
            border: Border {
                radius: 9.0.into(),
                ..Default::default()
            },
            ..Default::default()
        });

    let brand = row![
        badge,
        column![
            text("rustDownload").size(14).color(p.text),
            text("Manager").size(11).color(p.muted),
        ]
        .spacing(1)
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .padding(Padding::from([6, 8]));

    let mut nav = Column::new().spacing(3);
    nav = nav.push(nav_button(d.all_downloads, count_all, app.filter == FilterKey::All, FilterKey::All, p));
    nav = nav.push(nav_button(d.active, count_active, app.filter == FilterKey::Active, FilterKey::Active, p));
    nav = nav.push(nav_button(d.completed, count_done, app.filter == FilterKey::Completed, FilterKey::Completed, p));

    nav = nav.push(
        container(text(d.categories).size(10).color(p.muted))
            .padding(Padding::from([12, 10])),
    );

    for cat in FileCategory::ALL {
        let count = items.iter().filter(|i| i.category == cat).count();
        let active = app.filter == FilterKey::Category(cat);
        nav = nav.push(nav_button(category_label(cat, d), count, active, FilterKey::Category(cat), p));
    }

    container(column![brand, space().height(8), scrollable(nav)].spacing(4))
        .width(210)
        .height(Length::Fill)
        .padding(10)
        .style(move |_| sidebar_style(p))
        .into()
}

fn nav_button(
    label: &'static str,
    count: usize,
    active: bool,
    key: FilterKey,
    p: Palette,
) -> Element<'static, Message> {
    let content = row![
        text(label).size(12.5).width(Length::Fill),
        if count > 0 {
            text(count.to_string()).size(11).color(if active { p.accent } else { p.muted })
        } else {
            text("").size(11)
        }
    ]
    .align_y(Alignment::Center)
    .spacing(6);

    button(content)
        .width(Length::Fill)
        .padding(Padding::from([7, 10]))
        .style(nav_btn_style(active, p))
        .on_press(Message::SelectFilter(key))
        .into()
}

fn toolbar_view<'a>(app: &'a App, p: Palette, d: &'static Dict) -> Element<'a, Message> {
    let left = row![
        button(text(format!("+ {}", d.add_url)).size(12))
            .padding(Padding::from([6, 12]))
            .style(primary_btn_style(p))
            .on_press(Message::OpenAddModal),
        button(text(d.pause_all).size(12))
            .padding(Padding::from([6, 10]))
            .style(ghost_btn_style(p))
            .on_press(Message::PauseAll),
        button(text(d.resume_all).size(12))
            .padding(Padding::from([6, 10]))
            .style(ghost_btn_style(p))
            .on_press(Message::ResumeAll),
        button(text(d.clear_done).size(12))
            .padding(Padding::from([6, 10]))
            .style(ghost_btn_style(p))
            .on_press(Message::ClearDone),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let search = text_input(d.search_placeholder, &app.search)
        .on_input(Message::SearchChanged)
        .size(12)
        .padding(Padding::from([6, 9]))
        .width(190);

    let right = row![
        search,
        button(text(if app.dark { d.light_mode } else { d.dark_mode }).size(11.5))
            .padding(Padding::from([6, 9]))
            .style(ghost_btn_style(p))
            .on_press(Message::ToggleDark),
        button(text(d.extensions).size(12))
            .padding(Padding::from([6, 10]))
            .style(ghost_btn_style(p))
            .on_press(Message::OpenWizard),
        button(text(d.settings).size(12))
            .padding(Padding::from([6, 10]))
            .style(ghost_btn_style(p))
            .on_press(Message::OpenSettings),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    container(
        row![left, space().width(Length::Fill), right]
            .align_y(Alignment::Center)
            .spacing(8),
    )
    .width(Length::Fill)
    .padding(Padding::from([10, 14]))
    .style(move |_| surface_bar_style(p))
    .into()
}

fn filtered_items(app: &App) -> Vec<&DownloadItemView> {
    let q = app.search.trim().to_ascii_lowercase();
    app.snapshot
        .items
        .iter()
        .filter(|item| {
            let match_filter = match app.filter {
                FilterKey::All => true,
                FilterKey::Active => matches!(
                    item.state,
                    DownloadState::Downloading | DownloadState::Probing | DownloadState::Queued
                ),
                FilterKey::Completed => item.state == DownloadState::Completed,
                FilterKey::Category(cat) => item.category == cat,
            };
            if !match_filter {
                return false;
            }
            if !q.is_empty() {
                return item.file_name.to_ascii_lowercase().contains(&q)
                    || item.url.to_ascii_lowercase().contains(&q);
            }
            true
        })
        .collect()
}

fn download_list_view<'a>(app: &'a App, p: Palette, d: &'static Dict) -> Element<'a, Message> {
    let items = filtered_items(app);
    if items.is_empty() {
        return container(
            column![
                text(d.empty_title).size(16).color(p.text),
                text(d.empty_hint).size(12.5).color(p.muted),
            ]
            .spacing(6)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .padding(32)
        .into();
    }

    let header = row![
        text(d.col_name).size(11).color(p.muted).width(Length::FillPortion(4)),
        text(d.col_size).size(11).color(p.muted).width(120),
        text(d.col_progress).size(11).color(p.muted).width(160),
        text(d.col_speed).size(11).color(p.muted).width(85),
        text(d.col_eta).size(11).color(p.muted).width(65),
        text(d.col_state).size(11).color(p.muted).width(92),
        text("").width(165),
    ]
    .spacing(8)
    .padding(Padding::from([6, 12]));

    let mut list = Column::new().spacing(6);
    for item in items {
        let selected = app.selected_id == Some(item.id);
        let st_color = state_color(item.state, p);

        let name_col = column![
            text(truncate(&item.file_name, 52)).size(12.5).color(p.text),
            if let Some(err) = &item.error_message {
                text(truncate(err, 64)).size(10.5).color(p.err)
            } else {
                text(
                    item.source_browser
                        .as_deref()
                        .unwrap_or(if item.kind == DownloadKind::Video {
                            "yt-dlp"
                        } else {
                            ""
                        }),
                )
                .size(10.5)
                .color(p.muted)
            }
        ]
        .spacing(1)
        .width(Length::FillPortion(4));

        let size_txt = text(format_total_or_recv(
            item.received_bytes,
            item.total_bytes,
            item.state == DownloadState::Completed,
        ))
        .size(11.5)
        .color(p.text)
        .width(120);

        let prog = row![
            progress_bar(0.0..=1.0, item.progress as f32)
                .girth(7)
                .style(prog_bar_style(item.state, p)),
            text(format_percent(item.progress))
                .size(11)
                .color(p.muted)
                .width(40),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(160);

        let speed_txt = text(format_speed(item.speed)).size(11.5).color(p.text).width(85);
        let eta_txt = text(format_eta(item.eta_seconds)).size(11.5).color(p.muted).width(65);

        let badge = container(text(state_label(item.state, d)).size(10.5))
            .padding(Padding::from([2, 8]))
            .style(move |_| badge_style(st_color));
        let state_cell = container(badge).width(92);

        let is_active = item.state.is_active();
        let can_resume = matches!(
            item.state,
            DownloadState::Paused | DownloadState::Failed | DownloadState::Cancelled
        );

        let mut actions = Row::new().spacing(4).align_y(Alignment::Center);
        if is_active {
            actions = actions.push(
                button(text(d.pause).size(10.5))
                    .padding(Padding::from([3, 7]))
                    .style(ghost_btn_style(p))
                    .on_press(Message::Pause(item.id)),
            );
        } else if can_resume {
            actions = actions.push(
                button(text(d.resume).size(10.5))
                    .padding(Padding::from([3, 7]))
                    .style(primary_btn_style(p))
                    .on_press(Message::Resume(item.id)),
            );
        } else if item.state == DownloadState::Completed {
            if let Some(fp) = &item.final_path {
                actions = actions.push(
                    button(text(d.open_file).size(10.5))
                        .padding(Padding::from([3, 7]))
                        .style(primary_btn_style(p))
                        .on_press(Message::OpenFile(fp.clone())),
                );
                actions = actions.push(
                    button(text(d.show_in_folder).size(10.5))
                        .padding(Padding::from([3, 7]))
                        .style(ghost_btn_style(p))
                        .on_press(Message::RevealFile(fp.clone())),
                );
            }
        }
        actions = actions.push(
            button(text(d.details).size(10.5))
                .padding(Padding::from([3, 6]))
                .style(ghost_btn_style(p))
                .on_press(Message::OpenDetail(item.id)),
        );
        actions = actions.push(
            button(text("x").size(10.5))
                .padding(Padding::from([3, 6]))
                .style(danger_btn_style(p))
                .on_press(Message::Remove(item.id)),
        );

        let r = row![
            name_col,
            size_txt,
            prog,
            speed_txt,
            eta_txt,
            state_cell,
            container(actions).width(165),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let card = button(
            container(r)
                .width(Length::Fill)
                .padding(Padding::from([8, 12]))
                .style(move |_| row_container_style(selected, p)),
        )
        .padding(0)
        .style(|_, _| button::Style {
            background: None,
            ..Default::default()
        })
        .on_press(Message::SelectRow(item.id));

        list = list.push(card);
    }

    column![
        header,
        scrollable(list.padding(Padding::from([0, 12]))).height(Length::Fill),
    ]
    .spacing(4)
    .padding(Padding::from([8, 0]))
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn status_bar_view<'a>(app: &'a App, p: Palette, d: &'static Dict) -> Element<'a, Message> {
    let dot_color = if app.snapshot.server.running { p.ok } else { p.err };
    let bridge_text = if app.snapshot.server.running {
        format!("{}: 127.0.0.1:{}", d.bridge_listening, app.snapshot.server.port)
    } else {
        d.bridge_stopped.to_string()
    };

    let dot = container(text(""))
        .width(8)
        .height(8)
        .style(move |_| container::Style {
            background: Some(dot_color.into()),
            border: Border {
                radius: 4.0.into(),
                ..Default::default()
            },
            ..Default::default()
        });

    let left = row![dot, text(bridge_text).size(11.5).color(p.muted)]
        .spacing(7)
        .align_y(Alignment::Center);

    let right = if app.snapshot.active_count > 0 {
        text(format!(
            "{} {} | {}",
            app.snapshot.active_count,
            d.active.to_lowercase(),
            format_speed(app.snapshot.total_speed)
        ))
        .size(11.5)
        .color(p.muted)
    } else {
        text("").size(11.5)
    };

    container(
        row![left, space().width(Length::Fill), right].align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6, 14]))
    .style(move |_| surface_bar_style(p))
    .into()
}

pub fn detail_view<'a>(app: &'a App, win: iced::window::Id, item_id: uuid::Uuid) -> Element<'a, Message> {
    let p = palette(app.dark);
    let d = dict(resolve_lang(&app.settings.language));

    let Some(item) = app.snapshot.items.iter().find(|i| i.id == item_id) else {
        return container(text("Loading...").color(p.muted))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into();
    };

    // Pending confirmation view (FDM / MC Download Manager style)
    if item.state == DownloadState::Queued && item.received_bytes == 0 {
        return confirm_download_view(app, win, item, p, d);
    }

    let st_color = state_color(item.state, p);
    let header = column![
        row![
            text(truncate(&item.file_name, 56)).size(15).color(p.text).width(Length::Fill),
            container(text(state_label(item.state, d)).size(11))
                .padding(Padding::from([2, 9]))
                .style(move |_| badge_style(st_color)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        text(truncate(&item.url, 80)).size(11).color(p.muted),
        if !item.stage.is_empty() {
            text(&item.stage).size(11.5).color(p.accent)
        } else {
            text("").size(1)
        },
        if let Some(err) = &item.error_message {
            text(err).size(11.5).color(p.err)
        } else {
            text("").size(1)
        }
    ]
    .spacing(3);

    let metric = |label: &'static str, val: String| {
        container(
            column![
                text(label).size(10).color(p.muted),
                text(val).size(13).color(p.text),
            ]
            .spacing(2),
        )
        .padding(8)
        .width(Length::Fill)
        .style(move |_| card_style(p))
    };

    let metrics = row![
        metric(d.col_progress, format_percent(item.progress)),
        metric(
            d.col_size,
            format_total_or_recv(
                item.received_bytes,
                item.total_bytes,
                item.state == DownloadState::Completed
            )
        ),
        metric(d.col_speed, format_speed(item.speed)),
        metric(d.col_eta, format_eta(item.eta_seconds)),
    ]
    .spacing(8);

    let overall_bar = progress_bar(0.0..=1.0, item.progress as f32)
        .girth(12)
        .style(prog_bar_style(item.state, p));

    let mut body = Column::new().spacing(10).push(header).push(metrics).push(overall_bar);

    if !item.segments.is_empty() {
        let mut strip = Row::new().spacing(2);
        let mut seg_rows = Column::new().spacing(4);
        for (i, seg) in item.segments.iter().enumerate() {
            let len = seg.length().max(1);
            let frac = (seg.received as f32 / len as f32).clamp(0.0, 1.0);
            strip = strip.push(
                progress_bar(0.0..=1.0, frac)
                    .girth(10)
                    .style(prog_bar_style(item.state, p)),
            );
            let status = if seg.is_done() {
                d.seg_done
            } else if seg.received > 0 {
                d.seg_receiving
            } else {
                d.seg_waiting
            };
            seg_rows = seg_rows.push(
                row![
                    text(format!("{}", i + 1)).size(11).color(p.muted).width(24),
                    text(format!("{} - {}", format_bytes(seg.start), format_bytes(seg.end)))
                        .size(11)
                        .color(p.text)
                        .width(Length::Fill),
                    text(format_bytes(seg.received)).size(11).color(p.text).width(78),
                    text(format!("{:.0}%", frac * 100.0)).size(11).color(p.muted).width(42),
                    text(status).size(11).color(p.muted).width(70),
                ]
                .spacing(6),
            );
        }
        body = body.push(strip);
        body = body.push(
            container(
                column![
                    row![
                        text("#").size(10.5).color(p.muted).width(24),
                        text(d.seg_range).size(10.5).color(p.muted).width(Length::Fill),
                        text(d.seg_downloaded).size(10.5).color(p.muted).width(78),
                        text("%").size(10.5).color(p.muted).width(42),
                        text(d.seg_status).size(10.5).color(p.muted).width(70),
                    ]
                    .spacing(6),
                    scrollable(seg_rows).height(Length::Fill),
                ]
                .spacing(5),
            )
            .padding(10)
            .height(Length::Fill)
            .style(move |_| card_style(p)),
        );
    } else if item.kind == DownloadKind::Video {
        let show_log = app.show_log_map.get(&item_id).copied().unwrap_or(true);
        body = body.push(
            button(text(format!("{} {}", if show_log { "v" } else { ">" }, d.detail_log)).size(11.5))
                .style(ghost_btn_style(p))
                .padding(Padding::from([4, 8]))
                .on_press(Message::ToggleLog(item_id)),
        );
        if show_log {
            body = body.push(
                container(scrollable(text(if item.log.is_empty() {
                    "Waiting for yt-dlp output..."
                } else {
                    &item.log
                }).size(11).color(p.text)))
                .padding(10)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| card_style(p)),
            );
        }
    } else {
        body = body.push(space().height(Length::Fill));
    }

    let is_active = item.state.is_active();
    let can_resume = matches!(
        item.state,
        DownloadState::Paused | DownloadState::Failed | DownloadState::Cancelled
    );

    let mut btns = Row::new().spacing(6);
    if is_active {
        btns = btns.push(
            button(text(d.pause).size(12))
                .style(ghost_btn_style(p))
                .padding(Padding::from([6, 12]))
                .on_press(Message::Pause(item.id)),
        );
    }
    if can_resume {
        btns = btns.push(
            button(text(d.download_in_browser).size(11.5))
                .style(ghost_btn_style(p))
                .padding(Padding::from([6, 10]))
                .on_press(Message::HandOffToBrowser(item.id, win)),
        );
        btns = btns.push(
            button(text(d.dont_use_on_site).size(11.5))
                .style(danger_btn_style(p))
                .padding(Padding::from([6, 10]))
                .on_press(Message::ExcludeSiteAndHandOff(item.id, win)),
        );
        btns = btns.push(
            button(text(d.resume).size(12))
                .style(primary_btn_style(p))
                .padding(Padding::from([6, 12]))
                .on_press(Message::Resume(item.id)),
        );
    }
    if !matches!(item.state, DownloadState::Completed | DownloadState::Cancelled) {
        btns = btns.push(
            button(text(d.cancel).size(12))
                .style(danger_btn_style(p))
                .padding(Padding::from([6, 12]))
                .on_press(Message::Cancel(item.id)),
        );
    }
    if item.state == DownloadState::Completed {
        if let Some(fp) = &item.final_path {
            btns = btns.push(
                button(text(d.open_file).size(12))
                    .style(primary_btn_style(p))
                    .padding(Padding::from([6, 12]))
                    .on_press(Message::OpenFile(fp.clone())),
            );
            btns = btns.push(
                button(text(d.show_in_folder).size(12))
                    .style(ghost_btn_style(p))
                    .padding(Padding::from([6, 12]))
                    .on_press(Message::RevealFile(fp.clone())),
            );
        }
    }
    btns = btns.push(
        button(text(d.close).size(12))
            .style(ghost_btn_style(p))
            .padding(Padding::from([6, 12]))
            .on_press(Message::CloseWindow(win)),
    );

    let footer = row![
        checkbox(app.settings.auto_close_detail)
            .label(d.auto_close_complete)
            .on_toggle(Message::ToggleAutoClose)
            .size(15)
            .text_size(11.5),
        space().width(Length::Fill),
        btns,
    ]
    .align_y(Alignment::Center);

    container(body.push(footer))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(16)
        .style(move |_| container::Style {
            background: Some(p.bg.into()),
            text_color: Some(p.text),
            ..Default::default()
        })
        .into()
}

fn confirm_download_view<'a>(
    app: &'a App,
    win: iced::window::Id,
    item: &'a DownloadItemView,
    p: Palette,
    d: &'static Dict,
) -> Element<'a, Message> {
    let id = item.id;
    let draft = app.confirm_drafts.get(&id);
    let file_name = draft
        .map(|dr| dr.file_name.as_str())
        .unwrap_or(item.file_name.as_str());
    let fallback_dir = if item.directory.as_os_str().is_empty() {
        app.settings.download_directory.to_string_lossy().to_string()
    } else {
        item.directory.to_string_lossy().to_string()
    };
    let dir_val = draft
        .map(|dr| dr.directory.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback_dir.as_str());
    let final_dir_preview = if app.settings.organize_by_category {
        std::path::Path::new(dir_val)
            .join(item.category.folder_name())
            .to_string_lossy()
            .to_string()
    } else {
        dir_val.to_string()
    };
    let segments = draft
        .map(|dr| dr.segments)
        .unwrap_or(if item.requested_segments > 0 {
            item.requested_segments
        } else {
            app.settings.default_segments
        });
    let dont_ask = draft.map(|dr| dr.dont_ask_again).unwrap_or(false);

    let kind_badge_text = if item.kind == DownloadKind::Video {
        d.kind_video
    } else {
        d.kind_file
    };
    let kind_color = if item.kind == DownloadKind::Video {
        p.warn
    } else {
        p.accent
    };

    let mut form = Column::new()
        .spacing(10)
        .push(
            row![
                text(d.confirm_title).size(16).color(p.text),
                container(text(kind_badge_text).size(10.5))
                    .padding(Padding::from([2, 8]))
                    .style(move |_| badge_style(kind_color)),
                if let Some(browser) = &item.source_browser {
                    container(text(browser).size(10.5))
                        .padding(Padding::from([2, 8]))
                        .style(move |_| badge_style(p.muted))
                } else {
                    container(text("")).padding(0)
                },
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .push(
            container(text(truncate(&item.url, 76)).size(11.5).color(p.muted))
                .padding(8)
                .width(Length::Fill)
                .style(move |_| card_style(p)),
        );

    if item.kind == DownloadKind::File {
        form = form
            .push(text(d.col_name).size(11.5).color(p.muted))
            .push(
                text_input("", file_name)
                    .on_input(move |s| Message::ConfirmFileNameChanged(id, s))
                    .padding(8),
            );
    } else {
        form = form
            .push(text(d.col_name).size(11.5).color(p.muted))
            .push(text(truncate(&item.file_name, 64)).size(12.5).color(p.text));
    }

    form = form
        .push(text(d.save_to).size(11.5).color(p.muted))
        .push(
            row![
                text_input("", dir_val)
                    .on_input(move |s| Message::ConfirmDirChanged(id, s))
                    .padding(8)
                    .width(Length::Fill),
                button(text(d.use_default).size(12))
                    .style(ghost_btn_style(p))
                    .padding(Padding::from([7, 10]))
                    .on_press(Message::ConfirmUseDefaultDir(id)),
                button(text(d.browse).size(12))
                    .style(ghost_btn_style(p))
                    .padding(Padding::from([7, 12]))
                    .on_press(Message::ConfirmBrowseDir(id)),
            ]
            .spacing(6),
        )
        .push(text(format!("-> {final_dir_preview}")).size(10.5).color(p.muted));

    if item.kind == DownloadKind::File {
        form = form.push(
            row![
                text(format!("{}: {}", d.connections, segments))
                    .size(12)
                    .color(p.text),
                slider(1..=16, segments, move |n| Message::ConfirmSegmentsChanged(id, n))
                    .width(Length::Fill),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        );
    }

    let site_host = mcdm_core::settings::site_key(&item.url).unwrap_or_default();
    let exclude_label = if site_host.is_empty() {
        d.dont_use_on_site.to_string()
    } else {
        format!("{} ({site_host})", d.dont_use_on_site)
    };

    form = form.push(space().height(Length::Fill)).push(
        row![
            checkbox(dont_ask)
                .label(d.dont_ask_again)
                .on_toggle(move |on| Message::ConfirmDontAskToggled(id, on))
                .size(15)
                .text_size(11.5),
            space().width(Length::Fill),
            button(text(d.download_in_browser).size(11))
                .style(ghost_btn_style(p))
                .padding(Padding::from([4, 9]))
                .on_press(Message::HandOffToBrowser(id, win)),
            button(text(exclude_label).size(11))
                .style(danger_btn_style(p))
                .padding(Padding::from([4, 9]))
                .on_press(Message::ExcludeSiteAndHandOff(id, win)),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    );

    let footer = row![
        button(text(d.cancel).size(12))
            .style(danger_btn_style(p))
            .padding(Padding::from([7, 14]))
            .on_press(Message::ConfirmCancel(id, win)),
        space().width(Length::Fill),
        button(text(d.download_later).size(12))
            .style(ghost_btn_style(p))
            .padding(Padding::from([7, 14]))
            .on_press(Message::ConfirmLater(id, win)),
        button(text(d.start_download).size(12))
            .style(primary_btn_style(p))
            .padding(Padding::from([7, 16]))
            .on_press(Message::ConfirmStart(id, win)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    container(form.push(footer))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(18)
        .style(move |_| container::Style {
            background: Some(p.bg.into()),
            text_color: Some(p.text),
            ..Default::default()
        })
        .into()
}

fn add_modal<'a>(draft: &'a AddDraft, p: Palette, d: &'static Dict) -> Element<'a, Message> {
    let kind_toggle = row![
        button(text(d.kind_file).size(12))
            .width(Length::Fill)
            .padding(Padding::from([7, 10]))
            .style(nav_btn_style(draft.kind == DownloadKind::File, p))
            .on_press(Message::AddKindChanged(DownloadKind::File)),
        button(text(d.kind_video).size(12))
            .width(Length::Fill)
            .padding(Padding::from([7, 10]))
            .style(nav_btn_style(draft.kind == DownloadKind::Video, p))
            .on_press(Message::AddKindChanged(DownloadKind::Video)),
    ]
    .spacing(6);

    let mut form = Column::new()
        .spacing(10)
        .push(
            row![
                text(d.add_modal_title).size(15).color(p.text),
                space().width(Length::Fill),
                button(text("x").size(12))
                    .style(ghost_btn_style(p))
                    .padding(Padding::from([3, 8]))
                    .on_press(Message::CloseModal),
            ]
            .align_y(Alignment::Center),
        )
        .push(kind_toggle)
        .push(text(d.urls_label).size(11.5).color(p.muted))
        .push(
            text_input("https://example.com/file.zip", &draft.urls_text)
                .on_input(Message::AddUrlsChanged)
                .on_submit(Message::AddSubmit)
                .padding(8),
        );

    if draft.kind == DownloadKind::File {
        form = form
            .push(text(d.file_name_optional).size(11.5).color(p.muted))
            .push(
                text_input("auto-detect", &draft.file_name)
                    .on_input(Message::AddFileNameChanged)
                    .padding(8),
            );
    }

    form = form.push(text(d.save_to).size(11.5).color(p.muted)).push(
        row![
            text_input("", &draft.directory)
                .on_input(Message::AddDirChanged)
                .padding(8)
                .width(Length::Fill),
            button(text(d.browse).size(12))
                .style(ghost_btn_style(p))
                .padding(Padding::from([7, 12]))
                .on_press(Message::AddBrowseDir),
        ]
        .spacing(8),
    );

    if draft.kind == DownloadKind::File {
        form = form.push(
            row![
                text(format!("{}: {}", d.connections, draft.segments)).size(12).color(p.text),
                slider(1..=16, draft.segments, Message::AddSegmentsChanged).width(Length::Fill),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        );
    }

    if let Some(err) = &draft.error {
        form = form.push(text(err).size(11.5).color(p.err));
    }

    form = form.push(
        row![
            space().width(Length::Fill),
            button(text(d.cancel_btn).size(12))
                .style(ghost_btn_style(p))
                .padding(Padding::from([7, 14]))
                .on_press(Message::CloseModal),
            button(text(d.add_btn).size(12))
                .style(primary_btn_style(p))
                .padding(Padding::from([7, 14]))
                .on_press(Message::AddSubmit),
        ]
        .spacing(8),
    );

    container(form)
        .width(500)
        .padding(18)
        .style(move |_| card_style(p))
        .into()
}

fn settings_modal<'a>(draft: &'a SettingsDraft, p: Palette, d: &'static Dict) -> Element<'a, Message> {
    let tabs = row![
        tab_btn(d.tab_general, draft.tab == SettingsTab::General, SettingsTab::General, p),
        tab_btn(d.tab_video, draft.tab == SettingsTab::Video, SettingsTab::Video, p),
        tab_btn(d.tab_capture, draft.tab == SettingsTab::Capture, SettingsTab::Capture, p),
        tab_btn(d.tab_browser, draft.tab == SettingsTab::Browser, SettingsTab::Browser, p),
    ]
    .spacing(4);

    let body: Element<'_, Message> = match draft.tab {
        SettingsTab::General => {
            let langs = vec!["system".to_string(), "en".to_string(), "tr".to_string()];
            column![
                text(d.download_dir).size(11.5).color(p.muted),
                row![
                    text_input("", &draft.settings.download_directory.to_string_lossy())
                        .on_input(Message::SettingsDirChanged)
                        .padding(7)
                        .width(Length::Fill),
                    button(text(d.browse).size(12))
                        .style(ghost_btn_style(p))
                        .padding(Padding::from([6, 12]))
                        .on_press(Message::SettingsBrowseDir),
                ]
                .spacing(8),
                row![
                    text(format!("{}: {}", d.max_concurrent, draft.settings.max_concurrent_downloads)).size(12).width(220),
                    slider(1..=10, draft.settings.max_concurrent_downloads as u8, |v| Message::SettingsMaxConcurrentChanged(v as usize)),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                row![
                    text(format!("{}: {}", d.default_segments, draft.settings.default_segments)).size(12).width(220),
                    slider(1..=16, draft.settings.default_segments, Message::SettingsDefaultSegmentsChanged),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                row![
                    text(d.language).size(12).width(140),
                    pick_list(langs, Some(draft.settings.language.clone()), Message::SettingsLanguageChanged)
                        .placeholder(d.lang_system),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                checkbox(draft.settings.organize_by_category).label(d.organize_by_category).on_toggle(Message::SettingsOrganizeToggled).size(15).text_size(12),
                checkbox(draft.settings.ask_before_download).label(d.ask_before_download).on_toggle(Message::SettingsAskBeforeToggled).size(15).text_size(12),
                checkbox(draft.settings.auto_start).label(d.auto_start).on_toggle(Message::SettingsAutoStartToggled).size(15).text_size(12),
                checkbox(draft.settings.show_detail_on_start).label(d.show_detail_on_start).on_toggle(Message::SettingsDetailOnStartToggled).size(15).text_size(12),
                checkbox(draft.settings.watch_clipboard).label(d.watch_clipboard).on_toggle(Message::SettingsWatchClipboardToggled).size(15).text_size(12),
                checkbox(draft.settings.close_to_tray).label(d.close_to_tray).on_toggle(Message::SettingsCloseToTrayToggled).size(15).text_size(12),
                checkbox(draft.settings.start_minimized_to_tray).label(d.start_minimized).on_toggle(Message::SettingsStartMinimizedToggled).size(15).text_size(12),
                checkbox(draft.settings.launch_at_login).label(d.launch_at_login).on_toggle(Message::SettingsLaunchAtLoginToggled).size(15).text_size(12),
            ]
            .spacing(9)
            .into()
        }
        SettingsTab::Video => {
            let ytdlp_label = match &draft.tools {
                Some(t) if t.ytdlp_path.is_some() => {
                    format!("yt-dlp: {} ({})", d.tool_found, t.ytdlp_version.as_deref().unwrap_or("-"))
                }
                Some(_) => format!("yt-dlp: {}", d.tool_missing),
                None => "yt-dlp: ...".to_string(),
            };
            let ff_label = match &draft.tools {
                Some(t) if t.ffmpeg_path.is_some() => format!("ffmpeg: {}", d.tool_found),
                Some(_) => format!("ffmpeg: {}", d.tool_missing),
                None => "ffmpeg: ...".to_string(),
            };
            let js_label = match &draft.tools {
                Some(t) if t.deno_path.is_some() => format!("JS runtime: deno ({})", d.tool_found),
                Some(_) => {
                    if let Some((name, _)) =
                        mcdm_core::video::locate_js_runtime(&draft.settings.download_directory)
                    {
                        format!("JS runtime: {name} ({})", d.tool_found)
                    } else {
                        format!("JS runtime: {}", d.tool_missing)
                    }
                }
                None => "JS runtime: ...".to_string(),
            };

            let containers = vec![
                "mp4".to_string(),
                "webm".to_string(),
                "mkv".to_string(),
                "original".to_string(),
            ];
            let heights = vec![0, 2160, 1440, 1080, 720, 480, -1, -2];
            let height_label = match draft.settings.video_max_height {
                0 => d.quality_best.to_string(),
                -1 => d.quality_audio_m4a.to_string(),
                -2 => d.quality_audio_mp3.to_string(),
                h => format!("{h}p"),
            };

            column![
                container(
                    column![
                        row![
                            text(ytdlp_label).size(12.5).color(p.text).width(Length::Fill),
                            button(text(if draft.updating_ytdlp { d.updating } else { d.update_ytdlp }).size(12))
                                .style(primary_btn_style(p))
                                .padding(Padding::from([5, 12]))
                                .on_press_maybe(if draft.updating_ytdlp { None } else { Some(Message::UpdateYtDlp) }),
                        ]
                        .align_y(Alignment::Center),
                        row![
                            text(ff_label).size(12).color(p.muted),
                            text(js_label).size(12).color(p.muted),
                        ]
                        .spacing(16),
                        if let Some(m) = &draft.tool_message {
                            text(m).size(11.5).color(p.accent)
                        } else {
                            text("").size(1)
                        }
                    ]
                    .spacing(6),
                )
                .padding(10)
                .width(Length::Fill)
                .style(move |_| card_style(p)),
                row![
                    column![
                        text(d.video_container).size(11.5).color(p.muted),
                        pick_list(containers, Some(draft.settings.video_container.clone()), Message::SettingsVideoContainerChanged)
                            .width(Length::Fill),
                    ]
                    .spacing(4)
                    .width(Length::Fill),
                    column![
                        text(format!("{} ({})", d.video_quality, height_label)).size(11.5).color(p.muted),
                        pick_list(heights, Some(draft.settings.video_max_height), Message::SettingsVideoHeightChanged)
                            .width(Length::Fill),
                    ]
                    .spacing(4)
                    .width(Length::Fill),
                ]
                .spacing(12),
                text(d.custom_format).size(11.5).color(p.muted),
                text_input("bv*+ba/b", &draft.settings.video_format)
                    .on_input(Message::SettingsVideoFormatChanged)
                    .padding(7),
                text(d.ytdlp_custom_path).size(11.5).color(p.muted),
                text_input("auto", &draft.settings.ytdlp_path)
                    .on_input(Message::SettingsYtdlpPathChanged)
                    .padding(7),
            ]
            .spacing(10)
            .into()
        }
        SettingsTab::Capture => {
            let mut groups = Column::new().spacing(8);
            for g in capture::GROUPS {
                let checked = draft.settings.capture_group_ids.contains(g.id);
                let id_owned = g.id.to_string();
                groups = groups.push(
                    row![
                        checkbox(checked)
                            .label(category_label(g.category, d))
                            .on_toggle(move |on| Message::SettingsToggleCaptureGroup(id_owned.clone(), on))
                            .size(15)
                            .text_size(12.5)
                            .width(140),
                        text(g.extensions.join(", ")).size(11).color(p.muted),
                    ]
                    .align_y(Alignment::Center)
                    .spacing(8),
                );
            }
            groups
                .push(space().height(6))
                .push(text(d.custom_ext_label).size(11.5).color(p.muted))
                .push(
                    text_input("torrent, whl, pak", &draft.settings.custom_extensions)
                        .on_input(Message::SettingsCustomExtChanged)
                        .padding(7),
                )
                .into()
        }
        SettingsTab::Browser => {
            let mut site_rows = Column::new().spacing(5);
            if draft.settings.browser_only_sites.is_empty() {
                site_rows = site_rows.push(text(d.no_excluded_sites).size(11.5).color(p.muted));
            } else {
                for host in &draft.settings.browser_only_sites {
                    let h_owned = host.clone();
                    site_rows = site_rows.push(
                        container(
                            row![
                                text(host).size(12).color(p.text).width(Length::Fill),
                                button(text(d.remove_site).size(11))
                                    .style(danger_btn_style(p))
                                    .padding(Padding::from([3, 9]))
                                    .on_press(Message::SettingsRemoveSite(h_owned)),
                            ]
                            .align_y(Alignment::Center),
                        )
                        .padding(Padding::from([5, 10]))
                        .width(Length::Fill)
                        .style(move |_| card_style(p)),
                    );
                }
            }
            column![
                row![
                    column![
                        text(d.server_port).size(11.5).color(p.muted),
                        text_input("48213", &draft.port_text)
                            .on_input(Message::SettingsPortChanged)
                            .padding(7)
                            .width(160),
                    ]
                    .spacing(4),
                    space().width(Length::Fill),
                    button(text(d.open_wizard).size(12))
                        .style(primary_btn_style(p))
                        .padding(Padding::from([8, 14]))
                        .on_press(Message::OpenWizard),
                ]
                .align_y(Alignment::End),
                text(d.browser_only_sites).size(11.5).color(p.text),
                text(d.excluded_site_hint).size(10.5).color(p.muted),
                row![
                    text_input("wetransfer.com", &draft.new_site_input)
                        .on_input(Message::SettingsNewSiteChanged)
                        .on_submit(Message::SettingsAddSite)
                        .padding(7)
                        .width(Length::Fill),
                    button(text(format!("+ {}", d.add_site)).size(12))
                        .style(primary_btn_style(p))
                        .padding(Padding::from([7, 12]))
                        .on_press(Message::SettingsAddSite),
                ]
                .spacing(8),
                scrollable(site_rows).height(120),
            ]
            .spacing(8)
            .into()
        }
    };

    let card = column![
        row![
            text(d.settings).size(15).color(p.text),
            space().width(Length::Fill),
            button(text("x").size(12))
                .style(ghost_btn_style(p))
                .padding(Padding::from([3, 8]))
                .on_press(Message::CloseModal),
        ]
        .align_y(Alignment::Center),
        tabs,
        scrollable(container(body).padding(Padding::from([8, 2]))).height(310),
        row![
            space().width(Length::Fill),
            button(text(d.cancel_btn).size(12))
                .style(ghost_btn_style(p))
                .padding(Padding::from([7, 14]))
                .on_press(Message::CloseModal),
            button(text(d.save).size(12))
                .style(primary_btn_style(p))
                .padding(Padding::from([7, 14]))
                .on_press(Message::SettingsSave),
        ]
        .spacing(8),
    ]
    .spacing(10);

    container(card)
        .width(620)
        .padding(18)
        .style(move |_| card_style(p))
        .into()
}

fn tab_btn(label: &'static str, active: bool, tab: SettingsTab, p: Palette) -> Element<'static, Message> {
    button(text(label).size(12))
        .padding(Padding::from([6, 12]))
        .style(nav_btn_style(active, p))
        .on_press(Message::SettingsTabChanged(tab))
        .into()
}

fn wizard_modal<'a>(app: &'a App, p: Palette, d: &'static Dict) -> Element<'a, Message> {
    let mut cards = Column::new().spacing(8);
    for b in &app.browsers {
        let inst_color = if b.installed { p.ok } else { p.muted };
        let conn_color = if b.connected { p.ok } else { p.muted };
        let mut btns = Row::new().spacing(6);
        btns = btns.push(
            button(text(d.prepare_files).size(11.5))
                .style(primary_btn_style(p))
                .padding(Padding::from([5, 10]))
                .on_press(Message::PrepareBrowser(b.id.clone())),
        );
        if b.installed {
            btns = btns.push(
                button(text(d.open_ext_page).size(11.5))
                    .style(ghost_btn_style(p))
                    .padding(Padding::from([5, 10]))
                    .on_press(Message::OpenExtPage(b.id.clone())),
            );
        }
        if b.files_prepared {
            btns = btns.push(
                button(text(d.show_folder).size(11.5))
                    .style(ghost_btn_style(p))
                    .padding(Padding::from([5, 10]))
                    .on_press(Message::OpenExtFolder(b.id.clone())),
            );
        }

        cards = cards.push(
            container(
                column![
                    row![
                        column![
                            text(&b.name).size(13.5).color(p.text),
                            row![
                                container(text(if b.installed { d.installed } else { d.not_detected }).size(10.5))
                                    .padding(Padding::from([2, 7]))
                                    .style(move |_| badge_style(inst_color)),
                                container(text(if b.connected { d.connected } else { d.not_connected }).size(10.5))
                                    .padding(Padding::from([2, 7]))
                                    .style(move |_| badge_style(conn_color)),
                            ]
                            .spacing(6),
                        ]
                        .spacing(4)
                        .width(Length::Fill),
                        btns,
                    ]
                    .align_y(Alignment::Center),
                    text(if b.is_firefox { d.firefox_steps } else { d.chromium_steps })
                        .size(11)
                        .color(p.muted),
                ]
                .spacing(6),
            )
            .padding(10)
            .width(Length::Fill)
            .style(move |_| card_style(p)),
        );
    }

    let card = column![
        row![
            column![
                text(d.wizard_title).size(15).color(p.text),
                text(d.wizard_subtitle).size(11.5).color(p.muted),
            ]
            .spacing(2),
            space().width(Length::Fill),
            button(text("x").size(12))
                .style(ghost_btn_style(p))
                .padding(Padding::from([3, 8]))
                .on_press(Message::CloseModal),
        ]
        .align_y(Alignment::Center),
        scrollable(cards).height(340),
        if let Some(msg) = &app.wizard_status {
            text(msg).size(11.5).color(p.accent)
        } else {
            text("").size(1)
        },
        row![
            space().width(Length::Fill),
            button(text(d.close).size(12))
                .style(primary_btn_style(p))
                .padding(Padding::from([7, 16]))
                .on_press(Message::CloseModal),
        ],
    ]
    .spacing(10);

    container(card)
        .width(640)
        .padding(18)
        .style(move |_| card_style(p))
        .into()
}

fn clipboard_modal<'a>(
    urls: &'a [String],
    prefer_video: bool,
    stop_watching: bool,
    p: Palette,
    d: &'static Dict,
) -> Element<'a, Message> {
    let mut url_list = Column::new().spacing(4);
    for u in urls.iter().take(6) {
        url_list = url_list.push(text(truncate(u, 64)).size(11.5).color(p.text));
    }
    if urls.len() > 6 {
        url_list = url_list.push(text(format!("... +{}", urls.len() - 6)).size(11).color(p.muted));
    }

    let card = column![
        text(if urls.len() == 1 {
            d.clipboard_title_single
        } else {
            d.clipboard_title_multi
        })
        .size(15)
        .color(p.text),
        container(url_list)
            .padding(10)
            .width(Length::Fill)
            .style(move |_| card_style(p)),
        checkbox(stop_watching)
            .label(d.stop_watching)
            .on_toggle(Message::ClipboardToggleStopWatching)
            .size(14)
            .text_size(11.5),
        row![
            space().width(Length::Fill),
            button(text(d.ignore).size(12))
                .style(ghost_btn_style(p))
                .padding(Padding::from([6, 12]))
                .on_press(Message::ClipboardIgnore),
            if prefer_video {
                button(text(d.download_as_file).size(12))
                    .style(ghost_btn_style(p))
                    .padding(Padding::from([6, 12]))
                    .on_press(Message::ClipboardChoose(DownloadKind::File))
            } else {
                button(text(d.download_as_file).size(12))
                    .style(primary_btn_style(p))
                    .padding(Padding::from([6, 12]))
                    .on_press(Message::ClipboardChoose(DownloadKind::File))
            },
            if prefer_video {
                button(text(d.download_as_video).size(12))
                    .style(primary_btn_style(p))
                    .padding(Padding::from([6, 12]))
                    .on_press(Message::ClipboardChoose(DownloadKind::Video))
            } else {
                button(text(d.download_as_video).size(12))
                    .style(ghost_btn_style(p))
                    .padding(Padding::from([6, 12]))
                    .on_press(Message::ClipboardChoose(DownloadKind::Video))
            },
        ]
        .spacing(8),
    ]
    .spacing(12);

    container(card)
        .width(500)
        .padding(18)
        .style(move |_| card_style(p))
        .into()
}
