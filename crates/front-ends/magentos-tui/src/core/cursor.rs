//! A selection that stays on the same item while its list changes.
//!
//! Lists reload whenever the change log reports a commit, so rows move under
//! the operator: a task is created above the selection, or the selected task
//! leaves the needs-you list. A row number would then point at another item.
//! A [`Cursor`] remembers the item and keeps its row only as a fallback for
//! when the item goes away, so the selection lands on its nearest neighbour.

/// The selected item of one list, by key.
#[derive(Clone, Debug, PartialEq)]
pub struct Cursor<K> {
    /// The selected item, once the list had one.
    key: Option<K>,
    /// Where the selected item last was.
    row: usize,
}

impl<K> Default for Cursor<K> {
    fn default() -> Self {
        Self { key: None, row: 0 }
    }
}

impl<K: Clone + PartialEq> Cursor<K> {
    /// The selected row of a list with these keys, in order: the row of the
    /// selected item, or the nearest row to where it was.
    pub fn index(&self, keys: impl IntoIterator<Item = K>) -> usize {
        let mut length = 0;
        for (row, key) in keys.into_iter().enumerate() {
            if self.key.as_ref() == Some(&key) {
                return row;
            }
            length = row + 1;
        }
        clamp(self.row, length)
    }

    /// Follows the list after it changed: remembers where the selected item
    /// is now, or selects the item that took its place.
    pub fn settle(&mut self, keys: &[K]) {
        self.row = self.index(keys.iter().cloned());
        self.key = keys.get(self.row).cloned();
    }

    /// Selects the item `key`, wherever it is in the list.
    pub fn select(&mut self, key: K) {
        self.key = Some(key);
    }

    /// Moves the selection by `delta` rows, stopping at either end.
    pub fn move_by(&mut self, delta: isize, keys: &[K]) {
        let current = self.index(keys.iter().cloned());
        self.row = clamp(current.saturating_add_signed(delta), keys.len());
        self.key = keys.get(self.row).cloned();
    }
}

/// `row`, kept inside a list of `length` rows.
pub fn clamp(row: usize, length: usize) -> usize {
    row.min(length.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::Cursor;

    #[test]
    fn the_selection_follows_its_item_when_rows_move() {
        let mut cursor = Cursor::default();
        cursor.move_by(1, &['a', 'b', 'c']);
        assert_eq!(cursor.index(['a', 'b', 'c']), 1);

        // Two rows appear above the selection.
        assert_eq!(cursor.index(['x', 'y', 'a', 'b', 'c']), 3);
    }

    #[test]
    fn a_vanished_item_hands_the_selection_to_its_neighbour() {
        let mut cursor = Cursor::default();
        cursor.move_by(2, &['a', 'b', 'c', 'd']);
        cursor.settle(&['x', 'a', 'b', 'c', 'd']);
        assert_eq!(cursor.index(['x', 'a', 'b', 'c', 'd']), 3, "still c");

        // c goes away: the row it was on now holds d.
        cursor.settle(&['x', 'a', 'b', 'd']);
        assert_eq!(cursor.index(['x', 'a', 'b', 'd']), 3);
        // The last row goes away: the selection stops at the new end.
        cursor.settle(&['x', 'a']);
        assert_eq!(cursor.index(['x', 'a']), 1);
    }

    #[test]
    fn moving_stops_at_either_end_and_an_empty_list_selects_the_first_row() {
        let mut cursor = Cursor::default();
        assert_eq!(cursor.index(Vec::<char>::new()), 0);

        cursor.move_by(isize::MAX, &['a', 'b']);
        assert_eq!(cursor.index(['a', 'b']), 1);
        cursor.move_by(isize::MIN, &['a', 'b']);
        assert_eq!(cursor.index(['a', 'b']), 0);
    }
}
