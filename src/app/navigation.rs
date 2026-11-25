use super::{Action, Campfire, RoomEntry};
use crate::localization::tr;
use crate::ui::controls::{self, Icon};
use crate::ui::keyboard::{self, Panel, menu};
use crate::ui::theme::{
    accent_color, danger_color, muted_text_color, rail_color, sidebar_color, surface_color,
    text_color,
};
use eframe::egui::{self, RichText, Vec2};
use std::time::Instant;

impl Campfire {
    pub(super) fn draw_room_rail(&mut self, interface: &mut egui::Ui) -> egui::Rect {
        let talk = self.active_talk_shortcut();
        egui::Panel::left("rail")
            .exact_size(64.0)
            .frame(egui::Frame::new().fill(rail_color()).inner_margin(8))
            .show(interface, |interface| {
                interface.add_space(4.0);
                let home = interface
                    .add(
                        egui::Button::image(
                            egui::Image::new(&self.brand).fit_to_exact_size(Vec2::splat(46.0)),
                        )
                        .frame(false),
                    )
                    .on_hover_text("Campfire");
                home.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, home.enabled(), "Campfire")
                });
                Panel::Rooms.anchor(&home);
                keyboard::focus_outline(interface, &home, 12.0, accent_color());
                if home.clicked() {
                    self.voice_page = false;
                    self.friends_page = true;
                }
                interface.add_space(8.0);
                interface.separator();
                let rooms = crate::ui::room_views::visible_rooms(
                    self.settings.rooms.iter().enumerate().map(|(index, room)| {
                        crate::ui::room_views::RoomSummary {
                            index,
                            id: &room.id,
                            name: &room.name,
                        }
                    }),
                    &self.settings.favorite_rooms,
                    "",
                    crate::ui::room_views::RoomFilter::All,
                );
                for room in rooms {
                    let active = self.room.id.as_deref() == Some(room.id);
                    let (rect, response) =
                        interface.allocate_exact_size(Vec2::splat(46.0), egui::Sense::click());
                    interface.painter().rect_filled(
                        rect,
                        12.0,
                        if active {
                            accent_color()
                        } else {
                            surface_color()
                        },
                    );
                    keyboard::focus_outline(
                        interface,
                        &response,
                        12.0,
                        if active { rail_color() } else { accent_color() },
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            response.enabled(),
                            active,
                            room.name,
                        )
                    });
                    interface.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        room.name
                            .chars()
                            .next()
                            .unwrap_or('К')
                            .to_uppercase()
                            .to_string(),
                        egui::FontId::proportional(19.0),
                        if active {
                            sidebar_color()
                        } else {
                            text_color()
                        },
                    );
                    let favorite = self.settings.favorite_rooms.contains(room.id);
                    let unread = self.room_unread_count(room.id);
                    if unread > 0 {
                        let center = rect.right_top() + egui::vec2(-5.0, 6.0);
                        interface
                            .painter()
                            .circle_filled(center, 12.0, danger_color());
                        interface.painter().text(
                            center,
                            egui::Align2::CENTER_CENTER,
                            if unread > 99 {
                                "99+".into()
                            } else {
                                unread.to_string()
                            },
                            egui::FontId::proportional(10.0),
                            text_color(),
                        );
                    }
                    if favorite {
                        interface.painter().text(
                            rect.right_bottom() - egui::vec2(8.0, 8.0),
                            egui::Align2::CENTER_CENTER,
                            "★",
                            egui::FontId::proportional(12.0),
                            text_color(),
                        );
                    }
                    menu::on_widget(&response, talk, |interface| {
                        if unread > 0 && interface.button(tr!(mark_as_read)).clicked() {
                            self.actions.push(Action::MarkRoomRead(room.id.into()));
                            interface.close();
                        }
                        if interface
                            .button(if favorite {
                                tr!(remove_from_favorites)
                            } else {
                                tr!(add_to_favorites)
                            })
                            .clicked()
                        {
                            self.actions
                                .push(Action::ToggleFavoriteRoom(room.id.into()));
                            interface.close();
                        }
                        if interface.button(tr!(remove_room_from_list)).clicked() {
                            self.actions.push(Action::RemoveSavedRoom(room.id.into()));
                            interface.close();
                        }
                    });
                    let tooltip = if unread > 0 {
                        tr!(unread, room.name, unread = unread)
                    } else {
                        room.name.into()
                    };
                    if response.on_hover_text(tooltip).clicked() && !active {
                        self.actions.push(Action::SelectRoom(room.index));
                    }
                }
                interface.add_space(8.0);
                if controls::icon_button(interface, Icon::Plus, false, tr!(create_or_join_a_room))
                    .clicked()
                {
                    self.room_dialog = true;
                }
            })
            .response
            .rect
    }

    pub(super) fn resize_sidebar(
        &mut self,
        interface: &mut egui::Ui,
        rectangle: egui::Rect,
        maximum: f32,
        channels: bool,
    ) {
        let edge = if channels {
            rectangle.right()
        } else {
            rectangle.left()
        };
        let handle = egui::Rect::from_min_max(
            egui::pos2(edge - 4.0, rectangle.top()),
            egui::pos2(edge + 4.0, rectangle.bottom()),
        );
        let response = interface
            .interact(
                handle,
                egui::Id::new(if channels {
                    "resize_channels"
                } else {
                    "resize_members"
                }),
                egui::Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
            .on_hover_text(tr!(drag_or_press_double_click_or_press_enter_to));
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Slider,
                response.enabled(),
                if channels {
                    tr!(channel_list_width)
                } else {
                    tr!(member_list_width)
                },
            )
        });
        if response.hovered() || response.dragged() || response.has_focus() {
            interface.painter().vline(
                edge,
                rectangle.y_range(),
                egui::Stroke::new(1.0, accent_color()),
            );
        }
        let press_origin = interface.input(|input| input.pointer.press_origin());
        if interface.input(|input| input.pointer.primary_pressed())
            && let Some(origin) = press_origin
            && handle.contains(origin)
            && interface.ctx().layer_id_at(origin) == Some(interface.layer_id())
        {
            // Input may contain press and motion in the same frame. Use the
            // press position rather than requiring a prior hover at the edge.
            if interface.input(|input| input.pointer.primary_down()) {
                interface.ctx().set_dragged_id(response.id);
            }
        }
        let saved = if channels {
            &mut self.settings.panel_widths.channels
        } else {
            &mut self.settings.panel_widths.members
        };
        let minimum = if channels { 190.0 } else { 160.0 };
        let keyboard_step = if response.has_focus() {
            interface.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                );
            });
            interface.input_mut(|input| {
                let left = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft);
                let right = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight);
                (i8::from(right) - i8::from(left)) as f32 * if channels { 12.0 } else { -12.0 }
            })
        } else {
            0.0
        };
        if response.double_clicked()
            || (response.clicked() && !response.clicked_by(egui::PointerButton::Primary))
        {
            *saved = if channels { 250.0 } else { 205.0 };
            self.settings_changed_at = Some(Instant::now());
        } else if keyboard_step != 0.0 {
            let width = (saved.min(maximum) + keyboard_step).clamp(minimum, maximum);
            if *saved != width {
                *saved = width;
                self.settings_changed_at = Some(Instant::now());
            }
        } else if (interface.ctx().is_being_dragged(response.id) || response.drag_stopped())
            && let Some(pointer) = interface.input(|input| input.pointer.interact_pos())
        {
            let width = if channels {
                pointer.x - rectangle.left()
            } else {
                rectangle.right() - pointer.x
            }
            .clamp(minimum, maximum);
            if (*saved - width).abs() > 0.5 {
                *saved = width;
                self.settings_changed_at = Some(Instant::now());
            }
        }
    }

    pub(super) fn draw_channel_sidebar(
        &mut self,
        interface: &mut egui::Ui,
        show_members: bool,
    ) -> (egui::Rect, f32) {
        let maximum = self
            .settings
            .panel_widths
            .channel_maximum(interface.available_width(), show_members);
        let panel = egui::Panel::left("channels")
            .exact_size(self.settings.panel_widths.channels.min(maximum))
            .resizable(false)
            .frame(egui::Frame::new().fill(sidebar_color()).inner_margin(11))
            .show(interface, |interface| {
                self.draw_sidebar_header(interface);
                egui::Panel::bottom("profile")
                    .resizable(false)
                    .show_separator_line(false)
                    .frame(
                        egui::Frame::new()
                            .fill(surface_color())
                            .corner_radius(12)
                            .outer_margin(egui::Margin {
                                top: 6,
                                ..egui::Margin::ZERO
                            })
                            .inner_margin(9),
                    )
                    .show(interface, |interface| self.draw_profile_dock(interface));
                egui::ScrollArea::vertical()
                    .id_salt("room_navigation")
                    .show(interface, |interface| {
                        interface.spacing_mut().item_spacing.y = 3.0;
                        if controls::navigation_row(
                            interface,
                            tr!(friends),
                            Some(Icon::People),
                            self.friends_page,
                        )
                        .clicked()
                        {
                            self.friends_page = true;
                            self.voice_page = false;
                        }
                        if controls::navigation_row(
                            interface,
                            tr!(search_all_rooms),
                            Some(Icon::Search),
                            false,
                        )
                        .clicked()
                        {
                            self.open_all_history();
                        }
                        if self.room.handle.is_some() {
                            interface.add_space(16.0);
                            interface.label(
                                RichText::new(tr!(channels))
                                    .color(muted_text_color())
                                    .size(12.0)
                                    .strong(),
                            );
                            for channel in crate::chat::channels::TextChannel::ALL {
                                let unread = self.room.id.as_ref().map_or(0, |room_id| {
                                    self.settings.read_markers.count(&channel.scope(room_id))
                                });
                                let mut label = format!("#   {}", channel.label());
                                if unread > 0 {
                                    label.push_str(&format!("  ({unread})"));
                                }
                                let selected = !self.voice_page
                                    && !self.friends_page
                                    && self.chat.channel == channel;
                                if controls::navigation_row(interface, &label, None, selected)
                                    .clicked()
                                {
                                    self.actions.push(Action::SelectTextChannel(channel));
                                }
                            }
                            let selected_voice = (self.call.in_voice || self.voice_page)
                                .then_some(self.call.voice_channel);
                            if let Some(channel) = crate::ui::voice_channels::show(
                                interface,
                                &self.room.members,
                                selected_voice,
                                self.call.in_voice,
                                |interface, member| {
                                    self.room.avatars.show(
                                        interface,
                                        &member.name,
                                        &member.address.id.to_string(),
                                        21.0,
                                        member.presence.shows_speaking(),
                                    );
                                },
                            ) {
                                self.actions.push(Action::SelectVoiceChannel(channel));
                            }
                        }
                    });
            });
        (panel.response.rect, maximum)
    }

    fn draw_sidebar_header(&mut self, interface: &mut egui::Ui) {
        let title = if self.room.name.is_empty() {
            "Campfire"
        } else {
            &self.room.name
        };
        let menu = interface
            .horizontal(|interface| {
                interface
                    .add_sized(
                        egui::vec2((interface.available_width() - 42.0).max(70.0), 38.0),
                        egui::Label::new(RichText::new(title).strong().size(17.0)).truncate(),
                    )
                    .on_hover_text(title);
                controls::toolbar_icon(interface, Icon::More, false, false, tr!(rooms))
            })
            .inner;
        Panel::Channels.anchor(&menu);
        menu::button(
            &menu,
            egui::Popup::menu(&menu)
                .width(236.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
            |interface| {
                interface.label(RichText::new(tr!(rooms)).strong());
                interface.horizontal(|interface| {
                    for (filter, label) in [
                        (crate::ui::room_views::RoomFilter::All, tr!(all)),
                        (crate::ui::room_views::RoomFilter::Favorites, tr!(favorites)),
                    ] {
                        if interface
                            .selectable_value(&mut self.settings.room_filter, filter, label)
                            .changed()
                        {
                            self.settings_changed_at = Some(Instant::now());
                        }
                    }
                });
                interface.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text(tr!(find_a_room))
                        .desired_width(f32::INFINITY),
                );
                let rooms = crate::ui::room_views::visible_rooms(
                    self.settings.rooms.iter().enumerate().map(|(index, room)| {
                        crate::ui::room_views::RoomSummary {
                            index,
                            id: &room.id,
                            name: &room.name,
                        }
                    }),
                    &self.settings.favorite_rooms,
                    &self.search,
                    self.settings.room_filter,
                );
                egui::ScrollArea::vertical()
                    .max_height(245.0)
                    .show(interface, |interface| {
                        if rooms.is_empty() {
                            interface.small(tr!(no_rooms_found));
                        }
                        for room in rooms {
                            interface.horizontal(|interface| {
                                let favorite = self.settings.favorite_rooms.contains(room.id);
                                if interface
                                    .small_button(if favorite { "★" } else { "☆" })
                                    .on_hover_text(if favorite {
                                        tr!(remove_from_favorites)
                                    } else {
                                        tr!(add_to_favorites)
                                    })
                                    .clicked()
                                {
                                    self.actions
                                        .push(Action::ToggleFavoriteRoom(room.id.into()));
                                }
                                if controls::navigation_row(
                                    interface,
                                    room.name,
                                    Some(Icon::Chat),
                                    self.room.id.as_deref() == Some(room.id),
                                )
                                .clicked()
                                {
                                    self.actions.push(Action::SelectRoom(room.index));
                                    self.search.clear();
                                    interface.close();
                                }
                            });
                        }
                    });
                if controls::navigation_row(interface, tr!(add_a_room), Some(Icon::Plus), false)
                    .clicked()
                {
                    self.room_dialog = true;
                    self.room_entry = RoomEntry::Create;
                    interface.close();
                }
                if self.room.handle.is_some() {
                    let saved_room = self
                        .room
                        .id
                        .as_ref()
                        .filter(|id| self.settings.rooms.iter().any(|room| &room.id == *id));
                    let label = if saved_room.is_some() {
                        tr!(leave_and_remove_from_list)
                    } else {
                        tr!(leave_room)
                    };
                    if interface
                        .button(RichText::new(label).color(danger_color()))
                        .clicked()
                    {
                        self.actions.push(
                            saved_room
                                .cloned()
                                .map_or(Action::LeaveRoom, Action::RemoveSavedRoom),
                        );
                        interface.close();
                    }
                }
            },
        );
        interface.add_space(9.0);
    }
}
