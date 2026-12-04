//! Reusable Libadwaita + Material 3 preference rows, grouped cards, segmented controls, and banners.

use iced::alignment::Vertical;
use iced::widget::{button, column, container, row, slider, space, text, text_input, toggler};
use iced::{Alignment, Element, Length, Padding};

use crate::icons::UiIcon;
use crate::theme::{
    Palette, divider_line, info_banner as info_banner_style, inset_card, pref_card,
    segmented_button, slider_style, text_input_style, toggler_style,
    warning_banner as warning_banner_style,
};

/// A Libadwaita-style titled preference group (`title` + muted `subtitle` + tonal rounded card
/// with subtle hairline dividers between rows).
pub fn pref_group<'a, Message: 'a>(
    p: Palette,
    title: &'a str,
    subtitle: &'a str,
    rows: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut header_col = column![text(title).size(15).color(p.text)].spacing(2);
    if !subtitle.is_empty() {
        header_col = header_col.push(text(subtitle).size(12).color(p.text_muted));
    }

    let mut card_col = column![].spacing(0).width(Length::Fill);
    let len = rows.len();
    for (idx, item) in rows.into_iter().enumerate() {
        card_col = card_col.push(container(item).padding(Padding::from([12, 16])).width(Length::Fill));
        if idx + 1 < len {
            card_col = card_col.push(
                container(
                    container(space().height(1).width(Length::Fill))
                        .style(move |_| divider_line(p)),
                )
                .padding(Padding::from([0, 16]))
                .width(Length::Fill),
            );
        }
    }

    let card = container(card_col)
        .width(Length::Fill)
        .style(move |_| pref_card(p));

    column![header_col, card]
        .spacing(8)
        .width(Length::Fill)
        .into()
}

/// Standard two-line action row (`title` + muted `subtitle` on left, trailing control on right).
pub fn action_row<'a, Message: 'a>(
    p: Palette,
    title: &'a str,
    subtitle: &'a str,
    control: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut left = column![text(title).size(14).color(p.text)].spacing(2);
    if !subtitle.is_empty() {
        left = left.push(text(subtitle).size(12).color(p.text_muted));
    }

    row![
        container(left).width(Length::Fill),
        container(control.into()).align_y(Vertical::Center),
    ]
    .spacing(16)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

/// Toggle switch row.
pub fn toggle_row<'a, Message: Clone + 'a>(
    p: Palette,
    title: &'a str,
    subtitle: &'a str,
    checked: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    let sw = toggler(checked)
        .size(22.0)
        .on_toggle(on_toggle)
        .style(move |t, s| toggler_style(p)(t, s));
    action_row(p, title, subtitle, sw)
}

/// Pill-segmented selector row for discrete enum choices.
pub fn segmented_row<'a, T, Message>(
    p: Palette,
    title: &'a str,
    subtitle: &'a str,
    options: &[(&'a str, T)],
    selected: T,
    on_select: impl Fn(T) -> Message + 'a,
) -> Element<'a, Message>
where
    T: Copy + PartialEq + 'a,
    Message: Clone + 'a,
{
    let total = options.len();
    let mut seg = row![].spacing(3).align_y(Alignment::Center);
    for (idx, &(label, value)) in options.iter().enumerate() {
        let active = value == selected;
        let is_first = idx == 0;
        let is_last = idx + 1 == total;
        let btn = button(text(label).size(12))
            .padding(Padding::from([6, 12]))
            .on_press(on_select(value))
            .style(move |t, s| segmented_button(p, active, is_first, is_last)(t, s));
        seg = seg.push(btn);
    }

    action_row(p, title, subtitle, seg)
}

/// Integer `u32` slider row with a tabular value pill badge and optional disabled state.
#[allow(clippy::too_many_arguments)]
pub fn slider_row_u32<'a, Message: Clone + 'a>(
    p: Palette,
    title: &'a str,
    subtitle: &'a str,
    range: std::ops::RangeInclusive<u32>,
    step: u32,
    value: u32,
    value_label: String,
    enabled: bool,
    on_change: impl Fn(u32) -> Message + 'a,
) -> Element<'a, Message> {
    let mut left =
        column![text(title).size(14).color(if enabled { p.text } else { p.text_muted })].spacing(2);
    if !subtitle.is_empty() {
        left = left.push(text(subtitle).size(12).color(p.text_muted));
    }

    let badge = container(
        text(value_label)
            .size(12)
            .color(if enabled { p.on_secondary_container } else { p.text_muted }),
    )
    .padding(Padding::from([4, 10]))
    .style(move |_| inset_card(p));

    let sl = slider(range, value, on_change)
        .step(step)
        .width(Length::Fixed(185.0))
        .style(move |t, s| slider_style(p, enabled)(t, s));

    let controls: Element<'a, Message> = if enabled {
        row![sl, badge].spacing(10).align_y(Alignment::Center).into()
    } else {
        row![badge].align_y(Alignment::Center).into()
    };

    row![container(left).width(Length::Fill), controls]
        .spacing(14)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into()
}

/// Floating-point `f64` slider row with a tabular value pill badge and optional disabled state.
#[allow(clippy::too_many_arguments)]
pub fn slider_row_f64<'a, Message: Clone + 'a>(
    p: Palette,
    title: &'a str,
    subtitle: &'a str,
    range: std::ops::RangeInclusive<f64>,
    step: f64,
    value: f64,
    value_label: String,
    enabled: bool,
    on_change: impl Fn(f64) -> Message + 'a,
) -> Element<'a, Message> {
    let mut left =
        column![text(title).size(14).color(if enabled { p.text } else { p.text_muted })].spacing(2);
    if !subtitle.is_empty() {
        left = left.push(text(subtitle).size(12).color(p.text_muted));
    }

    let badge = container(
        text(value_label)
            .size(12)
            .color(if enabled { p.on_secondary_container } else { p.text_muted }),
    )
    .padding(Padding::from([4, 10]))
    .style(move |_| inset_card(p));

    let sl = slider(range, value, on_change)
        .step(step)
        .width(Length::Fixed(185.0))
        .style(move |t, s| slider_style(p, enabled)(t, s));

    let controls: Element<'a, Message> = if enabled {
        row![sl, badge].spacing(10).align_y(Alignment::Center).into()
    } else {
        row![badge].align_y(Alignment::Center).into()
    };

    row![container(left).width(Length::Fill), controls]
        .spacing(14)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into()
}

/// Single-line text input row with optional validation border highlight.
#[allow(clippy::too_many_arguments)]
pub fn text_row<'a, Message: Clone + 'a>(
    p: Palette,
    title: &'a str,
    subtitle: &'a str,
    placeholder: &'a str,
    value: &'a str,
    invalid: bool,
    width: f32,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    let input = text_input(placeholder, value)
        .on_input(on_input)
        .padding(Padding::from([7, 11]))
        .size(13)
        .width(Length::Fixed(width))
        .style(move |t, s| text_input_style(p, invalid)(t, s));
    action_row(p, title, subtitle, input)
}

/// Inline amber warning notice banner.
pub fn warning_banner<'a, Message: 'a>(p: Palette, msg: &'a str) -> Element<'a, Message> {
    container(
        row![
            UiIcon::Warning.view(16.0, p.warning),
            text(msg).size(12).color(p.warning),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([10, 14]))
    .width(Length::Fill)
    .style(move |_| warning_banner_style(p))
    .into()
}

/// Inline blue/neutral informational notice banner.
pub fn info_banner<'a, Message: 'a>(p: Palette, msg: &'a str) -> Element<'a, Message> {
    container(
        row![
            UiIcon::Info.view(16.0, p.info),
            text(msg).size(12).color(p.info),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([10, 14]))
    .width(Length::Fill)
    .style(move |_| info_banner_style(p))
    .into()
}
