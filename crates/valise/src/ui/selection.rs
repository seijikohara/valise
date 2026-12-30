//! The selected rows of a list.

use std::{collections::HashSet, hash::Hash};

use gpui_kit::Modifiers;

/// The rows that the user selected. A key identifies a row, so the selection
/// survives a new order of the rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection<K: Eq + Hash> {
    /// The row that the keyboard moves.
    cursor: Option<K>,
    /// The other end of a range.
    anchor: Option<K>,
    keys: HashSet<K>,
}

impl<K: Eq + Hash> Default for Selection<K> {
    fn default() -> Self {
        Self {
            cursor: None,
            anchor: None,
            keys: HashSet::new(),
        }
    }
}

impl<K: Clone + Eq + Hash> Selection<K> {
    /// Returns the row that the keyboard moves.
    pub fn cursor(&self) -> Option<&K> {
        self.cursor.as_ref()
    }

    pub fn contains(&self, key: &K) -> bool {
        self.keys.contains(key)
    }

    /// Returns the selected rows in the order of the list.
    pub fn in_order<'a>(&self, order: impl IntoIterator<Item = &'a K>) -> Vec<K>
    where
        K: 'a,
    {
        order
            .into_iter()
            .filter(|key| self.keys.contains(key))
            .cloned()
            .collect()
    }

    /// Selects only one row.
    pub fn select(&mut self, key: K) {
        self.keys = HashSet::from([key.clone()]);
        self.anchor = Some(key.clone());
        self.cursor = Some(key);
    }

    pub fn select_all(&mut self, order: &[K]) {
        self.keys = order.iter().cloned().collect();
        self.anchor = order.first().cloned();
        if self.cursor.is_none() {
            self.cursor = order.first().cloned();
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Changes the selection in the way of the Finder: the Command key adds or
    /// removes a row, and the Shift key selects a range.
    pub fn click(&mut self, key: K, modifiers: Modifiers, order: &[K]) {
        if modifiers.shift {
            self.extend_to(key, order);
        } else if modifiers.platform {
            if !self.keys.remove(&key) {
                self.keys.insert(key.clone());
            }
            self.anchor = Some(key.clone());
            self.cursor = Some(key);
        } else {
            self.select(key);
        }
    }

    /// Keeps the selection if it contains the row, or selects the row. A context
    /// menu applies to all selected rows.
    pub fn select_for_menu(&mut self, key: K) {
        if !self.contains(&key) {
            self.select(key);
        }
    }

    /// Moves the cursor by a number of rows. `extends` keeps the rows between
    /// the anchor and the cursor in the selection.
    pub fn step(&mut self, distance: isize, extends: bool, order: &[K]) {
        let Some(last) = order.len().checked_sub(1) else {
            return;
        };
        let target = match self.position(self.cursor.as_ref(), order) {
            Some(position) => position.saturating_add_signed(distance).min(last),
            // The first step starts outside the list.
            None if distance < 0 => order.len().saturating_add_signed(distance),
            None => (distance.unsigned_abs() - 1).min(last),
        };
        let key = order[target].clone();
        if extends {
            self.extend_to(key, order);
        } else {
            self.select(key);
        }
    }

    fn extend_to(&mut self, key: K, order: &[K]) {
        let anchor = self.position(self.anchor.as_ref(), order);
        let target = self.position(Some(&key), order);
        let (Some(anchor), Some(target)) = (anchor, target) else {
            self.select(key);
            return;
        };
        let range = anchor.min(target)..=anchor.max(target);
        self.keys = order[range].iter().cloned().collect();
        self.cursor = Some(key);
    }

    fn position(&self, key: Option<&K>, order: &[K]) -> Option<usize> {
        let key = key?;
        order.iter().position(|other| other == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDER: [char; 5] = ['a', 'b', 'c', 'd', 'e'];

    fn selected(selection: &Selection<char>) -> String {
        selection.in_order(&ORDER).into_iter().collect()
    }

    fn shift() -> Modifiers {
        Modifiers::shift()
    }

    fn command() -> Modifiers {
        Modifiers::command()
    }

    #[test]
    fn a_click_selects_in_the_way_of_the_finder() {
        let mut selection = Selection::default();
        selection.click('b', Modifiers::none(), &ORDER);
        assert_eq!(selected(&selection), "b");
        selection.click('d', shift(), &ORDER);
        assert_eq!(selected(&selection), "bcd");
        selection.click('a', shift(), &ORDER);
        assert_eq!(selected(&selection), "ab");
        selection.click('e', command(), &ORDER);
        assert_eq!(selected(&selection), "abe");
        selection.click('a', command(), &ORDER);
        assert_eq!(selected(&selection), "be");
        selection.click('c', Modifiers::none(), &ORDER);
        assert_eq!(selected(&selection), "c");
    }

    #[test]
    fn the_keyboard_moves_and_extends() {
        let mut selection = Selection::default();
        selection.step(1, false, &ORDER);
        assert_eq!(selected(&selection), "a");
        selection.step(1, false, &ORDER);
        selection.step(1, true, &ORDER);
        selection.step(1, true, &ORDER);
        assert_eq!(selected(&selection), "bcd");
        selection.step(-1, true, &ORDER);
        assert_eq!(selected(&selection), "bc");
        selection.step(isize::MAX, false, &ORDER);
        assert_eq!(selected(&selection), "e");
        selection.step(isize::MIN, false, &ORDER);
        assert_eq!(selected(&selection), "a");
        selection.step(1, false, &[]);
        assert_eq!(selected(&selection), "a");
    }

    #[test]
    fn the_first_step_starts_outside_the_list() {
        for (distance, expected) in [(1, "a"), (-1, "e"), (isize::MAX, "e"), (isize::MIN, "a")] {
            let mut selection = Selection::default();
            selection.step(distance, false, &ORDER);
            assert_eq!(selected(&selection), expected);
        }
    }

    #[test]
    fn a_menu_keeps_the_selection() {
        let mut selection = Selection::default();
        selection.select_all(&ORDER);
        selection.select_for_menu('c');
        assert_eq!(selected(&selection), "abcde");
        selection.select('a');
        selection.select_for_menu('c');
        assert_eq!(selected(&selection), "c");
    }
}
