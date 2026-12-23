//! Things by an id that is never given twice (PT146). The reference names
//! them by pointers and frees them; the port names them by the place in a
//! list, so that a kept id of a thing that is gone finds nothing, never a
//! later thing. [`Slots`] keeps the list in pages and frees a page once all
//! of its things are gone: what it holds follows the things that exist, not
//! all that ever did.

/// The things of a page.
const PAGE: usize = 64;

/// See the module's text.
#[derive(Clone, Debug)]
pub struct Slots<T> {
    pages: Vec<Option<Page<T>>>,
    /// The ids given so far.
    next: usize,
}

#[derive(Clone, Debug)]
struct Page<T> {
    slots: Vec<Option<T>>,
    /// The things that exist.
    live: usize,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Slots<T> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pages: Vec::new(),
            next: 0,
        }
    }

    /// The ids given so far, those of gone things included.
    #[must_use]
    pub const fn given(&self) -> usize {
        self.next
    }

    /// `thing` under the next id.
    pub fn push(&mut self, thing: T) -> usize {
        let id = self.next;
        self.skip();
        let page = self.pages[id / PAGE].get_or_insert_with(|| Page {
            slots: Vec::with_capacity(PAGE),
            live: 0,
        });
        // The page may have been freed since the id before this one.
        page.slots.resize_with(id % PAGE, || None);
        page.slots.push(Some(thing));
        page.live += 1;
        id
    }

    /// The next id given to nothing.
    pub fn skip(&mut self) {
        if self.next.is_multiple_of(PAGE) {
            self.pages.push(None);
        }
        self.next += 1;
    }

    /// The thing `id`, while it exists.
    #[must_use]
    pub fn get(&self, id: usize) -> Option<&T> {
        let page = self.pages.get(id / PAGE)?.as_ref()?;
        page.slots.get(id % PAGE)?.as_ref()
    }

    /// The thing `id`, while it exists.
    pub fn get_mut(&mut self, id: usize) -> Option<&mut T> {
        let page = self.pages.get_mut(id / PAGE)?.as_mut()?;
        page.slots.get_mut(id % PAGE)?.as_mut()
    }

    /// The thing `id` taken out; its id finds nothing from now on.
    pub fn take(&mut self, id: usize) -> Option<T> {
        let place = self.pages.get_mut(id / PAGE)?;
        let page = place.as_mut()?;
        let gone = page.slots.get_mut(id % PAGE)?.take()?;
        page.live -= 1;
        if page.live == 0 {
            *place = None;
        }
        Some(gone)
    }

    /// The things that exist, in the order of their ids.
    pub fn iter(&self) -> impl Iterator<Item = (usize, &T)> {
        let pages = self.pages.iter().enumerate();
        pages
            .filter_map(|(p, page)| Some((p, page.as_ref()?)))
            .flat_map(|(p, page)| {
                let slots = page.slots.iter().enumerate();
                slots.filter_map(move |(i, thing)| Some((p * PAGE + i, thing.as_ref()?)))
            })
    }

    /// [`Slots::iter`], to change them.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (usize, &mut T)> {
        let pages = self.pages.iter_mut().enumerate();
        pages
            .filter_map(|(p, page)| Some((p, page.as_mut()?)))
            .flat_map(|(p, page)| {
                let slots = page.slots.iter_mut().enumerate();
                slots.filter_map(move |(i, thing)| Some((p * PAGE + i, thing.as_mut()?)))
            })
    }

    /// All things taken out, in the order of their ids.
    pub fn take_all(&mut self) -> Vec<T> {
        let pages = std::mem::take(&mut self.pages);
        self.pages.resize_with(pages.len(), || None);
        let pages = pages.into_iter().flatten();
        pages.flat_map(|page| page.slots).flatten().collect()
    }

    /// The pages held, for tests of what is kept.
    #[must_use]
    pub fn pages(&self) -> usize {
        self.pages.iter().flatten().count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_gone_is_freed_and_its_id_finds_nothing() {
        let mut slots = Slots::new();
        let forever = slots.push(usize::MAX);
        let mut most = 0;
        // Each lives for a hundred ids.
        for n in 1..100_000 {
            assert_eq!(slots.push(n), n);
            if n > 100 {
                assert_eq!(slots.take(n - 100), Some(n - 100));
            }
            most = most.max(slots.pages());
        }
        assert!(most <= 4, "{most} pages held");
        assert_eq!(slots.given(), 100_000);
        assert_eq!(slots.iter().count(), 101);
        for gone in [1, 63, 64, 65, 5000, 99_899] {
            assert_eq!(slots.get(gone), None);
            assert_eq!(slots.get_mut(gone), None);
            assert_eq!(slots.take(gone), None);
        }
        assert_eq!(slots.get(100_000), None, "not given yet");
        assert_eq!(slots.get(forever), Some(&usize::MAX));
        assert!(slots.iter().map(|(id, _)| id).is_sorted());
    }

    #[test]
    fn a_page_freed_while_it_fills_goes_on_with_its_ids() {
        let mut slots = Slots::new();
        for n in 0..200 {
            assert_eq!(slots.push(n), n);
            assert_eq!(slots.take(n), Some(n));
            assert_eq!(slots.pages(), 0);
        }
        assert_eq!(slots.push(200), 200);
        assert_eq!(slots.get(199), None);
        for (id, thing) in slots.iter_mut() {
            assert_eq!(id, 200);
            *thing += 1;
        }
        assert_eq!(slots.get(200), Some(&201));
        slots.skip();
        assert_eq!((slots.push(7), slots.get(201)), (202, None));
        assert_eq!(slots.take_all(), [201, 7]);
        assert_eq!((slots.pages(), slots.push(8)), (0, 203));
    }
}
