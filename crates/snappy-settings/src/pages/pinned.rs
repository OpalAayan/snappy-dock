//! Page 5: Pinned Apps Order Shelf, Searchable App Picker, and Custom `[IconOverrides]`.

use iced::border::Radius;
use iced::widget::scrollable::Direction;
use iced::widget::{button, column, container, image, row, scrollable, space, text, text_input};
use iced::{Alignment, Background, Border, ContentFit, Element, Length, Padding};

use crate::app::{Message, SettingsApp};
use crate::icons::UiIcon;
use crate::theme::{
    Palette, badge_pill, chip_button, danger_ghost_button, inset_card, primary_pill_button,
    scrollable_style, text_input_style, tonal_pill_button,
};
use crate::widgets::pref_group;

/// Renders the Pinned Apps & Icon Overrides page.
pub fn view<'a>(app: &'a SettingsApp, p: Palette) -> Element<'a, Message> {
    // 1. Visual Pinned Dock Order Strip
    let shelf_body: Element<'a, Message> = if app.pinned.is_empty() {
        container(
            column![
                UiIcon::Pin.view(24.0, p.text_muted),
                text("No pinned applications yet")
                    .size(13)
                    .color(p.text_secondary),
                text("Pin apps from the list below or right-click a running icon on your dock.")
                    .size(11.5)
                    .color(p.text_muted),
            ]
            .spacing(6)
            .align_x(Alignment::Center),
        )
        .padding(Padding::from([20, 12]))
        .center_x(Length::Fill)
        .style(move |_| inset_card(p))
        .into()
    } else {
        let mut shelf_row = row![].spacing(10).padding(Padding::from([10, 12]));
        let total = app.pinned.len();
        for (idx, entry) in app.pinned.iter().enumerate() {
            let icon_elem = app_thumb(app.app_icons.cached_for_class(&entry.class_name), &entry.class_name, 34.0, p);
            let pos_badge = container(text(format!("{}", idx + 1)).size(10).color(p.on_primary))
                .padding(Padding::from([1, 6]))
                .style(move |_| badge_pill(p.primary, p.primary, p.on_primary));

            let mut left_btn = button(UiIcon::ArrowLeft.view(12.0, if idx > 0 { p.text } else { p.text_muted }))
                .padding(Padding::from([4, 6]))
                .style(move |t, s| tonal_pill_button(p)(t, s));
            if idx > 0 {
                left_btn = left_btn.on_press(Message::MovePinnedLeft(idx));
            }

            let mut right_btn = button(UiIcon::ArrowRight.view(
                12.0,
                if idx + 1 < total { p.text } else { p.text_muted },
            ))
            .padding(Padding::from([4, 6]))
            .style(move |t, s| tonal_pill_button(p)(t, s));
            if idx + 1 < total {
                right_btn = right_btn.on_press(Message::MovePinnedRight(idx));
            }

            let remove_btn = button(UiIcon::Close.view(11.0, p.text_secondary))
                .padding(Padding::from([4, 6]))
                .on_press(Message::UnpinAt(idx))
                .style(move |t, s| danger_ghost_button(p)(t, s));

            let card = container(
                column![
                    row![pos_badge, space().width(Length::Fill), remove_btn]
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    container(icon_elem).center_x(Length::Fill).padding(Padding::from([4, 0])),
                    text(short_class_label(&entry.class_name))
                        .size(11)
                        .color(p.text),
                    row![left_btn, right_btn]
                        .spacing(6)
                        .align_y(Alignment::Center),
                ]
                .spacing(6)
                .align_x(Alignment::Center)
                .width(Length::Fixed(92.0)),
            )
            .padding(8)
            .style(move |_| inset_card(p));

            shelf_row = shelf_row.push(card);
        }

        scrollable(shelf_row)
            .direction(Direction::Horizontal(scrollable::Scrollbar::default()))
            .width(Length::Fill)
            .style(move |t, s| scrollable_style(p)(t, s))
            .into()
    };

    let shelf_group = pref_group(
        p,
        "Pinned Dock Order",
        "Apps stay anchored in this exact left-to-right (or top-to-bottom) sequence.",
        vec![shelf_body],
    );

    // 2. Searchable Installed App Picker
    let search_bar = row![
        UiIcon::Search.view(15.0, p.text_muted),
        text_input(
            "Filter installed apps by name or WM class...",
            &app.app_search,
        )
        .on_input(Message::SearchAppsChanged)
        .padding(Padding::from([7, 10]))
        .size(13)
        .width(Length::Fill)
        .style(move |t, s| text_input_style(p, false)(t, s)),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let matches = app.filtered_installed_apps();
    let mut picker_rows: Vec<Element<'a, Message>> = vec![search_bar.into()];

    if matches.is_empty() {
        picker_rows.push(
            text("No matching .desktop applications found.")
                .size(12)
                .color(p.text_muted)
                .into(),
        );
    } else {
        for desktop_app in matches {
            let icon_handle = app
                .app_icons
                .cached_for_class(&desktop_app.class_name)
                .or_else(|| {
                    desktop_app
                        .icon
                        .as_deref()
                        .and_then(|name| app.app_icons.cached_for_icon_name(name))
                });
            let thumb = app_thumb(icon_handle, &desktop_app.class_name, 26.0, p);
            let pinned = app.is_pinned(&desktop_app.class_name);

            let action: Element<'a, Message> = if pinned {
                container(
                    row![
                        UiIcon::Check.view(12.0, p.on_secondary_container),
                        text("Pinned").size(11.5).color(p.on_secondary_container),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding(Padding::from([5, 11]))
                .style(move |_| badge_pill(p.secondary_container, p.outline_variant, p.on_secondary_container))
                .into()
            } else {
                let cls = desktop_app.class_name.clone();
                button(
                    row![
                        UiIcon::Plus.view(12.0, p.on_primary),
                        text("Pin").size(11.5).color(p.on_primary),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding(Padding::from([5, 12]))
                .on_press(Message::PinApp(cls))
                .style(move |t, s| primary_pill_button(p, false)(t, s))
                .into()
            };

            let app_row = row![
                thumb,
                column![
                    text(&desktop_app.name).size(13).color(p.text),
                    text(&desktop_app.class_name).size(11).color(p.text_muted),
                ]
                .spacing(1)
                .width(Length::Fill),
                action,
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Length::Fill);

            picker_rows.push(app_row.into());
        }
    }

    let picker_group = pref_group(
        p,
        "Add Installed Application",
        "Scans your XDG & Flatpak .desktop entries; resolved icons match live dock rendering.",
        picker_rows,
    );

    // 3. [IconOverrides] editor
    let add_override_row = row![
        text_input("Window class (e.g. firefox)", &app.override_class_input)
            .on_input(Message::OverrideClassChanged)
            .padding(Padding::from([7, 10]))
            .size(12.5)
            .width(Length::FillPortion(2))
            .style(move |t, s| text_input_style(p, false)(t, s)),
        text_input(
            "Icon name or /path/to/icon.svg",
            &app.override_icon_input,
        )
        .on_input(Message::OverrideIconChanged)
        .padding(Padding::from([7, 10]))
        .size(12.5)
        .width(Length::FillPortion(3))
        .style(move |t, s| text_input_style(p, false)(t, s)),
        button(
            row![
                UiIcon::Plus.view(12.0, p.text),
                text("Add").size(12).color(p.text),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([7, 12]))
        .on_press(Message::AddIconOverride)
        .style(move |t, s| chip_button(p, false)(t, s)),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let mut override_rows: Vec<Element<'a, Message>> = vec![add_override_row.into()];
    for (cls, icon_val) in &app.config.icon_overrides {
        let remove_key = cls.clone();
        override_rows.push(
            row![
                column![
                    text(cls).size(13).color(p.text),
                    text(icon_val).size(11.5).color(p.text_muted),
                ]
                .spacing(1)
                .width(Length::Fill),
                button(UiIcon::Trash.view(13.0, p.text_secondary))
                    .padding(Padding::from([6, 8]))
                    .on_press(Message::RemoveIconOverride(remove_key))
                    .style(move |t, s| danger_ghost_button(p)(t, s)),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into(),
        );
    }

    let overrides_group = pref_group(
        p,
        "Icon Overrides",
        "Map a compositor window class to an explicit XDG icon name or image path.",
        override_rows,
    );

    column![shelf_group, picker_group, overrides_group]
        .spacing(20)
        .width(Length::Fill)
        .into()
}

fn app_thumb<'a>(
    handle: Option<&image::Handle>,
    class_name: &str,
    size: f32,
    p: Palette,
) -> Element<'a, Message> {
    if let Some(h) = handle {
        return image(h.clone())
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .content_fit(ContentFit::Contain)
            .into();
    }

    let letter = short_class_label(class_name)
        .chars()
        .next()
        .unwrap_or('?')
        .to_ascii_uppercase()
        .to_string();

    container(text(letter).size((size * 0.46).max(11.0)).color(p.primary))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .center_x(Length::Fixed(size))
        .center_y(Length::Fixed(size))
        .style(move |_| container::Style {
            background: Some(Background::Color(p.surface_highest)),
            border: Border {
                color: p.outline_variant,
                width: 1.0,
                radius: Radius::from(size * 0.25),
            },
            ..Default::default()
        })
        .into()
}

fn short_class_label(class_name: &str) -> &str {
    let trimmed = class_name.trim();
    if let Some((_, tail)) = trimmed.rsplit_once('.')
        && !tail.is_empty()
    {
        return tail;
    }
    trimmed
}
