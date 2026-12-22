//! Saved hosts as a grid of cards: the VNC start page and the SFTP tab's
//! remote pane, before connecting, both pick a host this way.

use crate::hosts::HostList;
use egui::{RichText, Ui};

/// Size of one card.
pub(super) const CARD: egui::Vec2 = egui::vec2(168.0, 52.0);
/// Space between cards.
const GAP: f32 = 8.0;
/// From how many hosts on a filter box helps find one.
const FILTER_FROM: usize = 10;

/// A filter box (with many hosts, or while a filter is set, so it can still
/// be cleared after deletions brought the count down) over a wrapping grid
/// of the hosts it lets through: at most `per_row` cards wide, as narrow as
/// the cards shown so a short row can sit centred, and scrolling past
/// `max_height`. `card` draws host number `index` of `hosts`, normally with
/// [`host_card`]; `empty` is said when there are no hosts at all.
pub(super) fn host_grid(
    ui: &mut Ui,
    hosts: &HostList,
    filter: &mut String,
    per_row: usize,
    max_height: f32,
    empty: &str,
    mut card: impl FnMut(&mut Ui, usize),
) {
    if hosts.is_empty() {
        ui.label(RichText::new(empty).weak().small());
        return;
    }
    if hosts.hosts().len() >= FILTER_FROM || !filter.is_empty() {
        // Aligned as the caller lays out, but never stretched to the width.
        ui.with_layout(ui.layout().with_cross_justify(false), |ui| {
            ui.add(
                egui::TextEdit::singleline(filter)
                    .hint_text("🔍 Filter hosts")
                    .desired_width(280.0_f32.min(ui.available_width())),
            );
        });
        ui.add_space(6.0);
    }
    // What is left below the filter, so the grid's last row can be
    // scrolled into view.
    let max_height = max_height.min(ui.available_height());
    let needle = filter.trim().to_lowercase();
    let shown: Vec<usize> = hosts
        .hosts()
        .iter()
        .enumerate()
        .filter(|(_, host)| {
            needle.is_empty()
                || host.nickname.to_lowercase().contains(&needle)
                || host.host.to_lowercase().contains(&needle)
        })
        .map(|(index, _)| index)
        .collect();
    let fit = ((ui.available_width() + GAP) / (CARD.x + GAP)).floor().max(1.0) as usize;
    let columns = per_row.min(fit).min(shown.len().max(1));
    let width = ui
        .available_width()
        .min(columns as f32 * (CARD.x + GAP) - GAP);
    ui.allocate_ui_with_layout(
        egui::vec2(width, max_height),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            egui::ScrollArea::vertical()
                .id_salt("host_cards")
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
                    ui.horizontal_wrapped(|ui| {
                        if shown.is_empty() {
                            ui.label(RichText::new("No host matches the filter.").weak());
                        }
                        for &index in &shown {
                            card(ui, index);
                        }
                    });
                });
        },
    );
}

/// Height of `rows` rows of cards, for [`host_grid`]'s `max_height`.
pub(super) fn rows_height(rows: f32) -> f32 {
    rows * (CARD.y + GAP)
}

/// One saved host: its nickname over its address, highlighted when it is
/// the host in the form.
pub(super) fn host_card(ui: &mut Ui, nickname: &str, address: &str, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(CARD, egui::Sense::click());
    // For screen readers: a selectable button named after the host.
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            selected,
            format!("{nickname}, {address}"),
        )
    });
    if ui.is_rect_visible(rect) {
        let visuals = ui.visuals();
        let (fill, stroke) = if selected {
            (visuals.selection.bg_fill, visuals.selection.stroke)
        } else if response.hovered() {
            (visuals.widgets.hovered.weak_bg_fill, visuals.widgets.hovered.bg_stroke)
        } else {
            (visuals.widgets.inactive.weak_bg_fill, visuals.widgets.noninteractive.bg_stroke)
        };
        let text_color = if selected {
            visuals.selection.stroke.color
        } else {
            visuals.strong_text_color()
        };
        let weak_color = if selected { text_color } else { visuals.weak_text_color() };
        ui.painter().rect(rect, 6.0, fill, stroke, egui::StrokeKind::Inside);
        let inner = rect.shrink2(egui::vec2(10.0, 7.0));
        let title = egui::WidgetText::from(RichText::new(nickname).strong()).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            inner.width(),
            egui::TextStyle::Body,
        );
        let line = egui::WidgetText::from(RichText::new(address).size(12.0)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            inner.width(),
            egui::TextStyle::Body,
        );
        let painter = ui.painter();
        painter.galley(inner.left_top(), title, text_color);
        painter.galley(
            egui::pos2(inner.left(), inner.bottom() - line.size().y),
            line,
            weak_color,
        );
    }
    response
}
