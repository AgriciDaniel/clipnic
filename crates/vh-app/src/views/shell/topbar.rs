//! Shared header and older conversation controls.
use crate::assets::icon_svg;
use crate::state::{FilmTab, NavSection, StudioApp};
use crate::theme::Palette;
use crate::views::metrics::*;
use crate::views::primitives::{
    borderless_trigger, primary_button, specialist_avatar,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Placement, Sizable as _, StyledExt};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

fn topbar_section_breadcrumb(section: NavSection) -> (&'static str, &'static str) {
    match section {
        NavSection::AiTeam | NavSection::Library | NavSection::Workflows => {
            ("icons/book-open.svg", "Brain & Team")
        }
        other => (other.icon_path(), other.label()),
    }
}

/// The "..." menu of a conversation: rename, pin, fork, archive and delete. It moved here
/// from the sidebar list when the sidebar became three places.
fn conversation_menu_button(
    cid: vh_core::ConversationId,
    pinned: bool,
    archived: bool,
    p: Palette,
    cx: &mut Context<StudioApp>,
) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    Button::new("tb-conv-menu")
        .ghost()
        .size(px(CONTROL_H))
        .icon(icon_svg("icons/ellipsis.svg", ICON, p.text))
        .accessibility_label("Conversation actions")
        .tooltip("Conversation actions")
        .tooltip_placement(Placement::Bottom)
        .dropdown_menu(move |menu, _w, _cx| {
            let (c1, c2, c3, c4, c5) = (cid.clone(), cid.clone(), cid.clone(), cid.clone(), cid.clone());
            let (w1, w2, w3, w4, w5) = (weak.clone(), weak.clone(), weak.clone(), weak.clone(), weak.clone());
            menu.item(PopupMenuItem::new("Rename").on_click(move |_, window, cx| {
                let _ = w1.update(cx, |this, cx| {
                    this.start_rename_conversation(c1.clone(), window, cx);
                });
            }))
            .item(
                PopupMenuItem::new(if pinned { "Unpin" } else { "Pin" }).on_click(move |_, _w, cx| {
                    let _ = w2.update(cx, |this, cx| {
                        this.toggle_pin_conversation(&c2);
                        cx.notify();
                    });
                }),
            )
            .item(PopupMenuItem::new("Fork").on_click(move |_, _w, cx| {
                let _ = w3.update(cx, |this, cx| {
                    this.fork_conversation(&c3, cx);
                });
            }))
            .item(
                PopupMenuItem::new(if archived { "Unarchive" } else { "Archive" }).on_click(
                    move |_, _w, cx| {
                        let _ = w4.update(cx, |this, cx| {
                            this.toggle_archive_conversation(&c4);
                            cx.notify();
                        });
                    },
                ),
            )
            .separator()
            .item(PopupMenuItem::new("Delete").on_click(move |_, _w, cx| {
                let _ = w5.update(cx, |this, cx| {
                    this.delete_conversation_with_undo(&c5);
                    cx.notify();
                });
            }))
        })
}

pub fn render_topbar(app: &StudioApp, p: Palette, cx: &mut Context<StudioApp>) -> Option<Div> {
    if !app.final_check_open
        && matches!(
            app.active_section,
            NavSection::Projects | NavSection::Settings
        )
    {
        return None;
    }
    let right_cmd_btn = Button::new("tb-cmd-palette")
        .ghost()
        .xsmall()
        .compact()
        .rounded(px(8.0))
        .size(px(28.0))
        .icon(icon_svg("icons/search.svg", 13.5, p.text_muted))
        .tooltip("Command palette (Ctrl+K)")
        .tooltip_placement(Placement::Bottom)
        .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx)));

    let bar = div()
        .h(px(if app.studio_narrow {
            HEADER_H_NARROW
        } else {
            HEADER_H
        }))
        .border_b_1()
        .border_color(p.hairline_strong)
        .w_full()
        .px(px(if app.studio_narrow { 16. } else { 20. }))
        .h_flex()
        .items_center()
        .justify_between()
        .bg(p.canvas)
        .flex_shrink_0();

    if app.final_check_open {
        return Some(
            bar.child(
                borderless_trigger("back-to-edit", false, p)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.final_check_open = false;
                        this.active_section = NavSection::Studio;
                        this.film_tab = FilmTab::Review;
                        w.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .child(icon_svg("icons/arrow-left.svg", ICON, p.text))
                    .child("Back to editing"),
            ),
        );
    }
    Some(match app.active_section {
        NavSection::NewConversation => bar
            .child(div())
            .when(app.sidebar_collapsed, |el| el.child(right_cmd_btn)),
        NavSection::Conversation => {
            let conv = app
                .active_conversation_id
                .as_ref()
                .and_then(|cid| app.conversations.iter().find(|c| &c.id == cid));
            let title = conv.map_or_else(|| "Conversation".to_owned(), |c| c.title.clone());
            let participants: Vec<_> = conv
                .map(|c| c.participants.clone())
                .unwrap_or_default();
            let conv_id_fork = conv.map(|c| c.id.clone());
            let conv_menu = conv.map(|c| (c.id.clone(), c.pinned, c.archived));
            let renaming = conv.is_some_and(|c| app.renaming_conv_id.as_ref() == Some(&c.id));

            bar.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(10.0))
                    .flex_1()
                    .min_w_0()
                    .child(if renaming {
                        div()
                            .w(px(280.0))
                            .px(px(8.0))
                            .rounded(px(7.0))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.hairline_strong)
                            .child(Input::new(&app.conv_rename_input).appearance(false))
                            .into_any_element()
                    } else {
                        div()
                            .text_size(px(TEXT_BODY))
                            .font_medium()
                            .text_color(p.text)
                            .truncate()
                            .child(title)
                            .into_any_element()
                    })
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.0))
                            .children(
                                participants
                                    .iter()
                                    .take(4)
                                    .map(|aid| specialist_avatar(app, aid, 20.0, p)),
                            ),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .flex_shrink_0()
                    .gap(px(6.0))
                    .child(
                        Button::new("tb-conv-search")
                            .ghost()
                            .xsmall()
                            .compact()
                            .rounded(px(8.0))
                            .size(px(28.0))
                            .icon(icon_svg("icons/search.svg", 13.5, p.text_muted))
                            .tooltip("Search in conversation (Ctrl+F)")
                            .tooltip_placement(Placement::Bottom)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.in_chat_search_open = !this.in_chat_search_open;
                                if this.in_chat_search_open {
                                    let f = this.in_chat_search_input.read(cx).focus_handle(cx);
                                    window.focus(&f, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        borderless_trigger("tb-split-studio", app.split_studio_open, p)
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.toggle_split_studio();
                                cx.notify();
                            }))
                            .child(icon_svg(
                                "icons/columns-2.svg",
                                13.5,
                                if app.split_studio_open {
                                    p.text
                                } else {
                                    p.text_secondary
                                },
                            ))
                            .child(div().text_size(px(TEXT_BODY)).child(
                                if app.split_studio_open {
                                    "Studio Open"
                                } else {
                                    "Split Studio"
                                },
                            )),
                    )
                    .when_some(conv_id_fork, |el, cid| {
                        let fork_rest: Hsla = if app.is_dark {
                            rgb(0x8e_8e96).into()
                        } else {
                            p.text_secondary
                        };
                        let fork_hover: Hsla = if app.is_dark {
                            rgb(0xe4_e4e7).into()
                        } else {
                            p.text
                        };
                        el.child(
                            div().group("tb-fork-conv-grp").child(
                                Button::new("tb-fork-conv")
                                    .ghost()
                                    .xsmall()
                                    .compact()
                                    .rounded(px(8.0))
                                    .size(px(28.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(fork_rest)
                                            .group_hover("tb-fork-conv-grp", move |s| {
                                                s.text_color(fork_hover)
                                            })
                                            .child(
                                                svg()
                                                    .path("icons/git-branch.svg")
                                                    .size(px(TEXT_BODY)),
                                            ),
                                    )
                                    .tooltip("Fork conversation")
                                    .tooltip_placement(Placement::Bottom)
                                    .on_click(cx.listener(move |this, _, _w, cx| {
                                        this.fork_conversation(&cid, cx);
                                    })),
                            ),
                        )
                    })
                    .when_some(conv_menu, |el, (cid, pinned, archived)| {
                        el.child(conversation_menu_button(cid, pinned, archived, p, cx))
                    })
                    .when(app.sidebar_collapsed, |el| el.child(right_cmd_btn)),
            )
        }
        NavSection::Studio if app.film_tab == FilmTab::Media && app.selected_slug.is_none() => bar
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .flex_1()
                    .min_w_0()
                    .child(icon_svg("icons/film.svg", 14.5, p.text_muted))
                    .child(
                        div()
                            .text_size(px(TEXT_BODY))
                            .font_medium()
                            .text_color(p.text)
                            .truncate()
                            .child("Media"),
                    ),
            )
            .when(app.sidebar_collapsed, |el| el.child(right_cmd_btn)),
        NavSection::Studio => {
            let proj_title = app
                .selected_slug
                .as_ref()
                .and_then(|s| app.projects.iter().find(|pr| &pr.slug == s))
                .map_or_else(|| "Studio".to_owned(), |pr| pr.title.clone());

            let off_edit = app.film_tab != FilmTab::Review;
            let needs_you = app.final_check_attention_count();

            bar.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(10.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(TEXT_BODY))
                            .font_medium()
                            .text_color(p.text)
                            .truncate()
                            .child(proj_title),
                    )
                    .child(crate::views::studio_menu::render_studio_menu(app, p, cx)),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .flex_shrink_0()
                    .gap(px(GAP))
                    .when(off_edit, |el| {
                        el.child(
                            borderless_trigger("tb-back-to-edit", false, p)
                                .debug_selector(|| "tb-back-to-edit".into())
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.film_tab = FilmTab::Review;
                                    cx.notify();
                                }))
                                .child(div().text_size(px(TEXT_BODY)).child("Back to editing")),
                        )
                    })
                    .child(
                        borderless_trigger("tb-final-check", false, p)
                            .h(px(CONTROL_H))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .gap(px(6.0))
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.open_final_check();
                                cx.notify();
                            }))
                            .child(icon_svg("icons/check.svg", 13.0, p.text_secondary))
                            .child(div().text_size(px(TEXT_BODY)).child("Final check"))
                            .when(needs_you > 0, |el| {
                                el.child(
                                    div()
                                        .id("tb-final-check-count")
                                        .min_w(px(18.0))
                                        .h(px(18.0))
                                        .px(px(5.0))
                                        .rounded_full()
                                        .bg(p.primary)
                                        .text_color(p.primary_fg)
                                        .text_size(px(TEXT_META))
                                        .font_medium()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(needs_you.to_string()),
                                )
                            }),
                    )
                    .child(
                        primary_button("tb-export-ready", p)
                            .h(px(CONTROL_H))
                            .text_size(px(TEXT_BODY))
                            .child(icon_svg("icons/download.svg", ICON, p.primary_fg))
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.open_export_modal();
                                cx.notify();
                            }))
                            .child(if app.export_in_progress {
                                let label = if app.export_owner == app.selected_slug {
                                    "Export"
                                } else {
                                    "Other export"
                                };
                                format!("{label} {:.0}%", app.export_progress * 100.)
                            } else {
                                "Export".to_owned()
                            }),
                    )
                    .when(app.export_in_progress && !app.export_modal_open, |el| {
                        el.children(crate::views::export_modal::cancel_button(
                            app, "tb-export-cancel", p, cx,
                        ))
                    }),
            )
        }
        other => {
            let (icon_path, label) = topbar_section_breadcrumb(other);
            bar.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon_svg(icon_path, 14.5, p.text_muted))
                    .child(
                        div()
                            .text_size(px(TEXT_BODY))
                            .font_medium()
                            .text_color(p.text)
                            .child(label),
                    ),
            )
            .when(app.sidebar_collapsed, |el| el.child(right_cmd_btn))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::topbar_section_breadcrumb;
    use crate::state::NavSection;

    #[::core::prelude::v1::test]
    fn brain_and_team_sections_share_unified_breadcrumb() {
        for section in [NavSection::AiTeam, NavSection::Library, NavSection::Workflows] {
            let (icon, label) = topbar_section_breadcrumb(section);
            assert_eq!(icon, "icons/book-open.svg");
            assert_eq!(label, "Brain & Team");
        }
        assert_eq!(
            topbar_section_breadcrumb(NavSection::DesignCraft).1,
            "Design Craft"
        );
        assert_eq!(
            topbar_section_breadcrumb(NavSection::Components21st).1,
            "Motion & Engines"
        );
    }
}
