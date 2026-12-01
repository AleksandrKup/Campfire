//! Bounds of Iced's tooltip and pick-list overlays, available before base draw.
//!
//! Iced 0.14 `Group::layout` uses a full-viewport node containing the actual
//! overlay nodes. Tooltip and Menu roots instead bound their whole painted
//! panel, including padding. Stop there; descending into their text/list would
//! leave the popup background exposed to native video. This contract is tested
//! with the real Iced widgets, and must be reviewed on an Iced upgrade.

use iced::{
    Rectangle, Size,
    advanced::{Layout, Overlay, overlay, renderer},
};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Default)]
pub(super) struct Cache(Rc<RefCell<Vec<Rectangle>>>);

impl Cache {
    pub(super) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    pub(super) fn with_bounds<Result>(
        &self,
        inspect: impl FnOnce(&[Rectangle]) -> Result,
    ) -> Result {
        inspect(&self.0.borrow())
    }

    pub(super) fn wrap<'a, Message: 'a, Theme: 'a, Renderer: iced::advanced::Renderer + 'a>(
        &self,
        content: Option<overlay::Element<'a, Message, Theme, Renderer>>,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        match content {
            Some(content) => Some(overlay::Element::new(Box::new(Recorded {
                content,
                cache: self.clone(),
                replace: true,
            }))),
            None => {
                self.clear();
                None
            }
        }
    }

    fn record(&self, layout: Layout<'_>, viewport: Rectangle, replace: bool) {
        let mut current = self.0.borrow_mut();
        if replace {
            current.clear();
        }
        collect_panel_bounds(layout, viewport, 0, &mut current);
    }
}

fn collect_panel_bounds(
    layout: Layout<'_>,
    viewport: Rectangle,
    depth: usize,
    masks: &mut Vec<Rectangle>,
) {
    let bounds = layout.bounds();
    let mut children = layout.children().peekable();
    if bounds == viewport && children.peek().is_some() && depth < 32 {
        // Only Iced Group has this container shape among the overlays used by
        // Campfire. An empty/fullscreen leaf or excessive nesting falls back to
        // covering the viewport, never allowing native video over an overlay.
        for child in children {
            collect_panel_bounds(child, viewport, depth + 1, masks);
        }
    } else if let Some(bounds) = bounds.intersection(&viewport)
        && !masks.contains(&bounds)
    {
        masks.push(bounds);
    }
}

struct Recorded<'a, Message, Theme, Renderer> {
    content: overlay::Element<'a, Message, Theme, Renderer>,
    cache: Cache,
    replace: bool,
}

impl<Message, Theme, Renderer: iced::advanced::Renderer> Overlay<Message, Theme, Renderer>
    for Recorded<'_, Message, Theme, Renderer>
{
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> iced::advanced::layout::Node {
        let node = self.content.as_overlay_mut().layout(renderer, bounds);
        self.cache.record(
            Layout::new(&node),
            Rectangle::with_size(bounds),
            self.replace,
        );
        node
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
    ) {
        self.content
            .as_overlay()
            .draw(renderer, theme, style, layout, cursor);
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.content
            .as_overlay_mut()
            .operate(layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
    ) {
        self.content
            .as_overlay_mut()
            .update(event, layout, cursor, renderer, clipboard, shell);
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &Renderer,
    ) -> iced::mouse::Interaction {
        self.content
            .as_overlay()
            .mouse_interaction(layout, cursor, renderer)
    }

    fn overlay<'a>(
        &'a mut self,
        layout: Layout<'a>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        let cache = self.cache.clone();
        self.content
            .as_overlay_mut()
            .overlay(layout, renderer)
            .map(|content| {
                overlay::Element::new(Box::new(Recorded {
                    content,
                    cache,
                    replace: false,
                }))
            })
    }

    fn index(&self) -> f32 {
        self.content.as_overlay().index()
    }
}

#[cfg(test)]
mod tests;
