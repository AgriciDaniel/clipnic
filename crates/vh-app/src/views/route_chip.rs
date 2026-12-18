use super::primitives::{popover_shell, specialist_avatar};
use crate::{assets::icon_svg, state::StudioApp, theme::Palette};
use gpui_kit::component::{StyledExt as _, scroll::ScrollableElement as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use vh_core::AgentId;

pub fn render(app: &StudioApp, draft: &str, p: Palette, cx: &mut Context<StudioApp>) -> Div {
    let conv = app.docked_conversation();
    let lead = app.studio_lead(conv, draft, app.studio_chat_route.as_ref());
    let name = app.role_by_id(&lead).map_or(lead.as_str(), |r| &r.name);
    div()
        .relative()
        .h_flex()
        .child(
            div()
                .id("studio-route-chip")
                .test_support()
                .h_flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .bg(p.surface)
                .px(px(8.))
                .py(px(3.))
                .cursor_pointer()
                .hover(move |s| s.bg(p.surface_hover))
                .text_size(px(12.))
                .text_color(p.text_secondary)
                .child(specialist_avatar(app, &lead, 18., p))
                .child(format!("{name} is taking this"))
                .child(icon_svg("icons/chevron-down.svg", 12., p.text_muted))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| {
                    let open = !this.studio_routes.menu_open;
                    this.close_all_popovers();
                    this.studio_routes.menu_open = open;
                    cx.notify();
                })),
        )
        .when(app.studio_routes.menu_open, |el| {
            let mut team: Vec<_> = app.ai_roles.iter().collect();
            team.sort_by_key(|role| crate::studio_route::StudioRoute::menu_order(role));
            let selected = app.studio_pick(conv);
            let options = std::iter::once((None, "Automatic".to_owned())).chain(
                team.into_iter().map(|role| {
                    (
                        Some(AgentId::new(&role.id)),
                        format!("{} · {}", role.name, role.role),
                    )
                }),
            );
            let list = div()
                .id("studio-route-options")
                .max_h(px(228.))
                .overflow_y_scrollbar()
                .v_flex()
                .children(options.enumerate().map(|(i, (pick, label))| {
                    div()
                        .id(("studio-route", i))
                        .test_support()
                        .h_flex()
                        .flex_shrink_0()
                        .gap(px(6.))
                        .items_center()
                        .h(px(30.))
                        .px(px(6.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.surface_hover))
                        .text_size(px(12.))
                        .text_color(if selected == pick.as_ref() {
                            p.primary
                        } else {
                            p.text
                        })
                        .when_some(pick.as_ref(), |row, id| {
                            row.child(specialist_avatar(app, id, 18., p))
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pick_studio_agent(pick.clone());
                            cx.notify();
                        }))
                }));
            el.child(
                deferred(
                    popover_shell("studio-route-picker", 264., p)
                        .absolute()
                        .bottom_full()
                        .mb(px(4.))
                        .left_0()
                        .child(list),
                )
                .with_priority(3),
            )
        })
}
