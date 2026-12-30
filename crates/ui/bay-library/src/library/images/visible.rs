//! Only mounted views hold strong references. The decoder and path index use weak tickets,
//! so a late completion cannot retain or replace a removed image.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gpui::{Global, RenderImage};

/// Bound full-size source buffers, including work still finishing after a fast scroll.
const MAX_DECODES: usize = 3;

#[derive(Default)]
pub(super) struct Images {
    visible: HashMap<String, Weak<Thumbnail>>,
    running: usize,
    next_id: usize,
}

impl Global for Images {}

pub(super) struct Thumbnail {
    pub id: usize,
    pub image: OnceCell<Option<Arc<RenderImage>>>,
}

impl Images {
    pub fn forget(&mut self, path: &str) {
        self.visible.remove(path);
    }

    /// A shared thumbnail and whether this view should begin loading it. When all workers
    /// are busy, the next completion redraws the view and retries only still-visible paths.
    pub fn claim(&mut self, path: &str) -> Option<(Rc<Thumbnail>, bool)> {
        if let Some(existing) = self.visible.get(path).and_then(Weak::upgrade) {
            return Some((existing, false));
        }
        if self.running >= MAX_DECODES {
            return None;
        }
        self.running += 1;
        self.next_id += 1;
        let slot = Rc::new(Thumbnail {
            id: self.next_id,
            image: OnceCell::new(),
        });
        self.visible.insert(path.to_owned(), Rc::downgrade(&slot));
        Some((slot, true))
    }

    pub fn finish(&mut self, ticket: Weak<Thumbnail>, image: Option<Arc<RenderImage>>) {
        self.running -= 1;
        if let Some(slot) = ticket.upgrade() {
            let _ = slot.image.set(image);
        }
    }

    pub fn release(&mut self, path: &str, slot: &Rc<Thumbnail>) -> Option<Arc<RenderImage>> {
        if Rc::strong_count(slot) != 1 {
            return None;
        }
        if self
            .visible
            .get(path)
            .is_some_and(|current| current.ptr_eq(&Rc::downgrade(slot)))
        {
            self.forget(path);
        }
        slot.image.get()?.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels() -> Arc<RenderImage> {
        Arc::new(RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::new(512, 320),
        )]))
    }

    #[test]
    fn closing_the_last_view_releases_the_pixels_and_reopening_loads_again() {
        let mut images = Images::default();
        let (card, start) = images.claim("a").unwrap();
        assert!(start);
        let (preview, start) = images.claim("a").unwrap();
        assert!(!start);
        let image = pixels();
        let weak = Arc::downgrade(&image);
        images.finish(Rc::downgrade(&card), Some(image));
        assert!(images.release("a", &card).is_none());
        drop(card);
        assert!(weak.upgrade().is_some());
        assert!(images.release("a", &preview).is_some());
        drop(preview);
        assert!(weak.upgrade().is_none());
        assert!(images.visible.is_empty());
        assert!(images.claim("a").unwrap().1);
    }

    #[test]
    fn fast_scroll_bounds_work_and_a_late_load_cannot_revive_a_forgotten_path() {
        let mut images = Images::default();
        let (old, _) = images.claim("a").unwrap();
        let ticket = Rc::downgrade(&old);
        images.forget("a");
        let (new, _) = images.claim("a").unwrap();
        assert_ne!(old.id, new.id);
        let (other, _) = images.claim("b").unwrap();
        assert!(images.claim("c").is_none());
        images.release("a", &old);
        drop(old);
        images.finish(ticket, Some(pixels()));
        assert!(new.image.get().is_none());
        assert!(!images.claim("a").unwrap().1);
        assert!(images.claim("c").is_some());
        images.finish(Rc::downgrade(&other), None);
        assert!(!images.claim("b").unwrap().1);
    }
}
