//! Hover tooltips and 3-page context menu state, layout, hit-testing, and pure-CPU rendering.

mod layout;
mod render;
mod state;

pub use layout::{
    MAX_VISIBLE_WORKSPACES, MENU_CLOSE_TEXT_COLOR, MENU_HEADER_HEIGHT, MENU_HEADER_MARGIN,
    MENU_ITEM_HEIGHT, MENU_PADDING, MENU_RADIUS, MENU_SEP_HEIGHT, MENU_SPACING, MENU_WIDTH,
    MenuLayout, MenuRowLayout, POPUP_EDGE_GAP, ScrollbarLayout, TOOLTIP_FONT_SIZE,
    TOOLTIP_MAX_WIDTH, TOOLTIP_PAD_X, TOOLTIP_PAD_Y, TOOLTIP_RADIUS, measure_tooltip,
    tooltip_text_for_item,
};
pub use render::{render_context_menu, render_tooltip};
pub use state::{ContextMenuState, MenuCommand, MenuPage, MenuRowAction};
