use std::hash::{Hash, Hasher};
use rustc_hash::FxHasher;

use crate::{
    alloc::{
        header_of, set_fixed_len, table_len, table_slice, table_slice_mut,
        Alloc, Tag, FIXED_SIZE, HEADER_SIZE,
    },
    value::Value,
};

#[derive(Clone, Copy)]
pub(crate) struct TableSlot {
    // Both scanned by the collector, which walks slot tables on their own.
    // An empty slot holds undef as its key
    pub(crate) key: Value,
    pub(crate) val: Value
}

impl TableSlot {
    const EMPTY: TableSlot = TableSlot { key: Value::UNDEF, val: Value::UNDEF };

    pub(crate) fn is_occupied(&self) -> bool {
        !self.key.is_undef()
    }
}

/// Hash a key by its contents, never by address, since the collector
/// moves strings and boxed integers. Equal keys must hash the same,
/// which holds because an integer key is never equal to a string key
fn hash_key(key: Value) -> u64 {
    let mut hasher = FxHasher::default();

    if let Some(i) = key.to_i64() {
        // Fx alone leaves keys that differ only in their high bits,
        // such as packed fields, clustered in the low bits the index
        // is taken from, so the high half is folded in first. Keys
        // below 2^32 are unchanged, and keep landing in nearby slots
        // when they are close together, which is cache friendly
        let u = i as u64;
        hasher.write_u64(u ^ (u >> 32));
    } else if key.is_handle() {
        // Rotate the 48-bit id down into the low bits so sequential
        // handle ids stay well distributed, then fold the kind bits in
        let u = key.raw_bits().rotate_right(16);
        hasher.write_u64(u ^ (u >> 32));
    } else {
        key.as_str().hash(&mut hasher);
    }

    hasher.finish()
}

pub struct Dict {
    // Relocated by the collector, which walks the table on its own.
    // The capacity is the length of the table block this points at, so
    // it is read back from that block's header rather than stored here
    pub(crate) table: *mut TableSlot,
}

const THRESHOLD: usize = 75;

// Nothing but the pointer to the slot table. The entry count lives in
// the block header, which is what makes this a fixed-layout block.
const _: () = assert!(size_of::<Dict>() == FIXED_SIZE);

impl Dict {
    /// Tables are a power of two in length, so that an index is a hash
    /// masked down rather than divided
    fn table_capacity(capacity: usize) -> usize {
        std::cmp::max(capacity, 2).next_power_of_two()
    }

    /// Bytes a dict with a given capacity occupies, counting the headers
    /// of both the dict and its slot table
    pub fn alloc_size(capacity: usize) -> usize {
        HEADER_SIZE + size_of::<Dict>() +
        HEADER_SIZE + Self::table_capacity(capacity) * size_of::<TableSlot>()
    }

    /// Keys are strings, integers, or opaque handles. Floats are left out
    /// because an integer and a float can be equal, and would then need
    /// equal hashes
    pub fn is_valid_key(key: Value) -> bool {
        key.is_int64() || key.is_string() || key.is_handle()
    }

    /// Error message for a value that is not a valid key. The type is
    /// named rather than the value, since 1.0 would print as 1
    pub fn invalid_key_msg(key: Value) -> String {
        format!("dict keys must be strings, integers, or handles, got {:?}", key.type_of())
    }

    /// A key as it appears in error messages
    pub fn key_repr(key: Value) -> String {
        match key.to_str() {
            Some(s) => format!("'{}'", s),
            None => format!("{:?}", key),
        }
    }

    fn empty_table(capacity: usize, alloc: &mut Alloc) -> *mut TableSlot {
        debug_assert!(capacity.is_power_of_two());
        let table = alloc.alloc_table::<TableSlot>(capacity, Tag::SlotTable);

        // Zeroed memory would read as slots holding the key 0, which is
        // the all-zero fixnum, so every slot is marked empty explicitly
        table_slice_mut(table).fill(TableSlot::EMPTY);

        table
    }

    /// Allocate an empty dict with room for a given number of entries.
    ///
    /// The dict is allocated before its table, so that the two end up in
    /// the same order the collector puts them in, with the slots
    /// following the dict they belong to. No collection can happen
    /// between the two allocations: callers reserve the space up front.
    pub fn with_capacity(capacity: usize, alloc: &mut Alloc) -> Value
    {
        let capacity = Self::table_capacity(capacity);
        // alloc_fixed leaves the table pointer null, so the dict is
        // walkable between here and the table allocation below
        let dict = alloc.alloc_fixed(Tag::Dict, 0) as *mut Dict;
        unsafe { (*dict).table = Self::empty_table(capacity, alloc) };

        Value::dict(dict)
    }

    fn block(&self) -> *mut u8 {
        self as *const Dict as *mut u8
    }

    /// Number of entries held, which lives in the block header
    pub fn len(&self) -> usize {
        header_of(self.block()).fixed_len()
    }

    /// Find the slot holding a key, or the empty slot where it would go.
    /// Both lookups and inserts go through here. Collisions are resolved
    /// with linear probing, which relies on the table always having at
    /// least one empty slot to stop on
    fn get_slot<'a>(&'a mut self, key: Value) -> &'a mut TableSlot {
        debug_assert!(Self::is_valid_key(key));

        let table = table_slice_mut(self.table);
        let mask = table.len() - 1;
        let mut pos = hash_key(key) as usize & mask;

        loop {
            let slot_key = table[pos].key;

            if slot_key.is_undef() || slot_key == key {
                break;
            }

            pos = (pos + 1) & mask;
        }

        &mut table[pos]
    }

    /// Double the size of the table, moving every entry into a new one.
    /// The keys are known to be distinct, so each one only needs an empty
    /// slot, no key is compared, and the entry count stays the same
    fn double_size(&mut self, alloc: &mut Alloc) {
        let old_table = table_slice(self.table);
        let new_table = Self::empty_table(old_table.len() * 2, alloc);
        let slots = table_slice_mut(new_table);
        let mask = slots.len() - 1;

        for entry in old_table {
            if !entry.is_occupied() {
                continue;
            }

            let mut pos = hash_key(entry.key) as usize & mask;

            while slots[pos].is_occupied() {
                pos = (pos + 1) & mask;
            }

            slots[pos] = *entry;
        }

        self.table = new_table;
    }

    pub fn capacity(&self) -> usize {
        table_len(self.table)
    }

    pub const fn size_of_slot() -> usize {
        size_of::<TableSlot>()
    }

    /// Bytes the next set may need for a bigger table, zero if it fits
    pub fn will_allocate(&self) -> usize {
        if self.will_allocate_on_set() {
            return HEADER_SIZE + self.capacity() * 2 * Dict::size_of_slot();
        }

        0
    }

    fn will_allocate_on_set(&self) -> bool {
        let capacity = self.capacity();
        let len = self.len();

        // Note: we must never end up in a situation where there are no
        // free slots after an element is added, because the get_slot method
        // relies on there always being at least one free slot.
        // The load is compared without a division, since this runs on
        // every set
        (len + 1 == capacity) ||
        (100 * len > THRESHOLD * capacity)
    }

    /// Set the value associated with a key, which must be a valid key
    pub fn set(&mut self, key: Value, new_val: Value, alloc: &mut Alloc) {
        if self.will_allocate_on_set() {
            self.double_size(alloc);
        }

        let slot = self.get_slot(key);
        let was_occupied = slot.is_occupied();
        *slot = TableSlot { key, val: new_val };

        // Overwriting a key that is already there adds no entry
        if !was_occupied {
            // Update the length in the Dict object header
            let len = self.len();
            set_fixed_len(self.block(), len + 1);
        }
    }

    /// Get the value associated with a key, which must be a valid key
    pub fn get(&mut self, key: Value) -> Option<Value> {
        let slot = self.get_slot(key);
        if slot.is_occupied() { Some(slot.val) } else { None }
    }

    pub fn has(&mut self, key: Value) -> bool {
        self.get_slot(key).is_occupied()
    }

    /// Remove a key and return its value, or None if not present.
    /// Subsequent entries in the same probe cluster are shifted back to
    /// close the hole, so lookups stay valid without tombstones
    pub fn remove(&mut self, key: Value) -> Option<Value> {
        debug_assert!(Self::is_valid_key(key));

        let table = table_slice_mut(self.table);
        let mask = table.len() - 1;
        let mut hole = hash_key(key) as usize & mask;

        loop {
            let slot_key = table[hole].key;

            if slot_key.is_undef() {
                return None;
            }

            if slot_key == key {
                break;
            }

            hole = (hole + 1) & mask;
        }

        let removed = table[hole].val;
        let mut pos = (hole + 1) & mask;

        // Pull forward any displaced entry whose home slot precedes the
        // hole in the cluster, keeping every probe chain contiguous
        while table[pos].is_occupied() {
            let home = hash_key(table[pos].key) as usize & mask;
            let dist_hole = hole.wrapping_sub(home) & mask;
            let dist_pos = pos.wrapping_sub(home) & mask;

            if dist_hole < dist_pos {
                table[hole] = table[pos];
                hole = pos;
            }

            pos = (pos + 1) & mask;
        }

        table[hole] = TableSlot::EMPTY;
        let len = self.len();
        set_fixed_len(self.block(), len - 1);

        Some(removed)
    }

    /// Keys of the entries held, in table order
    pub fn keys(&self) -> impl Iterator<Item = Value> + '_ {
        table_slice(self.table).iter()
            .filter(|slot| slot.is_occupied())
            .map(|slot| slot.key)
    }
}

#[cfg(test)]
mod tests
{
    use super::*;
    use crate::str::Str;

    // No collection can happen in these tests, so the dict and the keys
    // stay put for the life of each test

    fn str_key(key: &str, alloc: &mut Alloc) -> Value
    {
        Str::new(key, alloc)
    }

    /// An integer key, boxed if it doesn't fit in a fixnum
    fn int_key(key: i64, alloc: &mut Alloc) -> Value
    {
        match Value::try_fixnum(key) {
            Some(v) => v,
            None => alloc.heap_int64(key),
        }
    }

    fn set(dict: &mut Value, key: &str, val: i64, alloc: &mut Alloc)
    {
        let key = str_key(key, alloc);
        dict.as_dict().set(key, Value::fixnum(val), alloc);
    }

    fn get(dict: &mut Value, key: &str, alloc: &mut Alloc) -> Option<Value>
    {
        let key = str_key(key, alloc);
        dict.as_dict().get(key)
    }

    /// Overwriting a key must not count as a new entry, or the table
    /// keeps growing under a dict that only ever holds one thing
    #[test]
    fn overwrite_keeps_len()
    {
        let mut alloc = Alloc::new();
        let mut dict = Dict::with_capacity(0, &mut alloc);

        // The growth check runs before the key is looked up, so it cannot
        // tell an overwrite from an insert and grows the smallest table
        // once regardless. It has to settle there
        set(&mut dict, "x", 0, &mut alloc);
        set(&mut dict, "x", 1, &mut alloc);
        let capacity = dict.as_dict().capacity();

        for i in 2..100 {
            set(&mut dict, "x", i, &mut alloc);
            assert_eq!(dict.as_dict().len(), 1);
            assert_eq!(dict.as_dict().capacity(), capacity);
        }

        assert_eq!(get(&mut dict, "x", &mut alloc), Some(Value::fixnum(99)));
    }

    /// The count has to survive the rehash, which puts every entry back
    /// through the same set path
    #[test]
    fn len_survives_growth()
    {
        let mut alloc = Alloc::new();
        let mut dict = Dict::with_capacity(0, &mut alloc);

        for i in 0..200 {
            set(&mut dict, &i.to_string(), i, &mut alloc);
            assert_eq!(dict.as_dict().len(), (i + 1) as usize);
        }

        // Overwrites after a rehash are still overwrites
        for i in 0..200 {
            set(&mut dict, &i.to_string(), i * 2, &mut alloc);
        }
        assert_eq!(dict.as_dict().len(), 200);

        for i in 0..200 {
            assert_eq!(get(&mut dict, &i.to_string(), &mut alloc), Some(Value::fixnum(i * 2)));
        }
    }

    /// The table has to keep a free slot for the probe loop to stop on,
    /// however the entries got there
    #[test]
    fn growth_keeps_a_free_slot()
    {
        let mut alloc = Alloc::new();
        let mut dict = Dict::with_capacity(0, &mut alloc);

        for i in 0..200 {
            // Every key is set twice, so the count only moves on the
            // first of each pair
            set(&mut dict, &(i / 2).to_string(), i, &mut alloc);

            let d = dict.as_dict();
            assert_eq!(d.len(), (i / 2 + 1) as usize);
            assert!(d.len() < d.capacity(), "no free slot left in the table");
        }
    }

    /// The key 0 is the all-zero word, the same bits as zeroed memory,
    /// so a fresh table must not appear to hold it
    #[test]
    fn zero_key_not_in_empty_dict()
    {
        let mut alloc = Alloc::new();
        let dict = Dict::with_capacity(16, &mut alloc);
        let zero = Value::fixnum(0);

        assert!(!dict.as_dict().has(zero));
        assert_eq!(dict.as_dict().get(zero), None);
        assert_eq!(dict.as_dict().keys().count(), 0);

        dict.as_dict().set(zero, Value::fixnum(7), &mut alloc);
        assert!(dict.as_dict().has(zero));
        assert_eq!(dict.as_dict().get(zero), Some(Value::fixnum(7)));
        assert_eq!(dict.as_dict().len(), 1);
    }

    #[test]
    fn int_keys()
    {
        let mut alloc = Alloc::new();
        let dict = Dict::with_capacity(0, &mut alloc);

        // Negative keys and keys spaced by a power of two included
        for i in -500..500 {
            dict.as_dict().set(Value::fixnum(i * 64), Value::fixnum(i), &mut alloc);
        }
        assert_eq!(dict.as_dict().len(), 1000);

        let d = dict.as_dict();
        for i in -500..500 {
            assert_eq!(d.get(Value::fixnum(i * 64)), Some(Value::fixnum(i)));
            assert!(!d.has(Value::fixnum(i * 64 + 1)));
        }
    }

    /// An integer key and the string of its digits are different keys
    #[test]
    fn int_and_string_keys_are_distinct()
    {
        let mut alloc = Alloc::new();
        let mut dict = Dict::with_capacity(0, &mut alloc);

        for i in 0..100 {
            dict.as_dict().set(Value::fixnum(i), Value::fixnum(i), &mut alloc);
            set(&mut dict, &i.to_string(), -i, &mut alloc);
        }
        assert_eq!(dict.as_dict().len(), 200);

        for i in 0..100 {
            assert_eq!(dict.as_dict().get(Value::fixnum(i)), Some(Value::fixnum(i)));
            assert_eq!(get(&mut dict, &i.to_string(), &mut alloc), Some(Value::fixnum(-i)));
        }

        let keys: Vec<Value> = dict.as_dict().keys().collect();
        assert_eq!(keys.len(), 200);
        assert_eq!(keys.iter().filter(|k| k.is_string()).count(), 100);
        assert_eq!(keys.iter().filter(|k| k.is_fixnum()).count(), 100);
    }

    /// Boxed integers are found by value, through a different box than
    /// the one the key was stored with
    #[test]
    fn boxed_int_keys()
    {
        let mut alloc = Alloc::new();
        let dict = Dict::with_capacity(0, &mut alloc);

        let vals = [
            i64::MIN, i64::MAX, Value::FIXNUM_MIN - 1, Value::FIXNUM_MAX + 1,
            Value::FIXNUM_MIN, Value::FIXNUM_MAX,
        ];

        for (i, v) in vals.iter().enumerate() {
            let key = int_key(*v, &mut alloc);
            dict.as_dict().set(key, Value::fixnum(i as i64), &mut alloc);
        }
        assert_eq!(dict.as_dict().len(), vals.len());

        for (i, v) in vals.iter().enumerate() {
            let key = int_key(*v, &mut alloc);
            assert_eq!(dict.as_dict().get(key), Some(Value::fixnum(i as i64)));

            // Overwriting through another box adds no entry
            dict.as_dict().set(key, Value::NIL, &mut alloc);
        }
        assert_eq!(dict.as_dict().len(), vals.len());

        assert!(!dict.as_dict().has(int_key(i64::MAX - 1, &mut alloc)));
    }

    /// Indices are hashes masked by the capacity, so it has to stay a
    /// power of two however the table got its size
    #[test]
    fn capacity_is_power_of_two()
    {
        let mut alloc = Alloc::new();

        for n in [0, 1, 2, 3, 5, 16, 17, 100] {
            let dict = Dict::with_capacity(n, &mut alloc);
            assert!(dict.as_dict().capacity().is_power_of_two());
            assert!(dict.as_dict().capacity() >= n);
        }

        let dict = Dict::with_capacity(0, &mut alloc);
        for i in 0..1000 {
            dict.as_dict().set(Value::fixnum(i), Value::NIL, &mut alloc);
            assert!(dict.as_dict().capacity().is_power_of_two());
        }
    }

    /// Keys that only differ in their high bits still have to be told
    /// apart by the low bits the index is taken from
    #[test]
    fn high_bit_int_keys()
    {
        let mut alloc = Alloc::new();
        let dict = Dict::with_capacity(0, &mut alloc);

        for i in 0..2000 {
            dict.as_dict().set(Value::fixnum(i << 45), Value::fixnum(i), &mut alloc);
        }
        assert_eq!(dict.as_dict().len(), 2000);

        for i in 0..2000 {
            assert_eq!(dict.as_dict().get(Value::fixnum(i << 45)), Some(Value::fixnum(i)));
        }
    }

    #[test]
    fn valid_keys()
    {
        use crate::value::HandleKind;
        let mut alloc = Alloc::new();

        assert!(Dict::is_valid_key(Value::fixnum(0)));
        assert!(Dict::is_valid_key(int_key(i64::MAX, &mut alloc)));
        assert!(Dict::is_valid_key(str_key("", &mut alloc)));
        assert!(Dict::is_valid_key(Value::handle(HandleKind::Actor, 0)));
        assert!(Dict::is_valid_key(Value::handle(HandleKind::TCPListener, 1)));
        assert!(Dict::is_valid_key(Value::handle(HandleKind::TCPStream, 2)));
        assert!(!Dict::is_valid_key(Value::try_flonum(1.0).unwrap()));
        assert!(!Dict::is_valid_key(Value::NIL));
        assert!(!Dict::is_valid_key(Value::TRUE));
        assert!(!Dict::is_valid_key(Value::UNDEF));
        assert!(!Dict::is_valid_key(Dict::with_capacity(0, &mut alloc)));
    }

    /// Handles are distinct from integers and from handles of other kinds
    #[test]
    fn handle_keys()
    {
        use crate::value::HandleKind;
        let mut alloc = Alloc::new();
        let dict = Dict::with_capacity(0, &mut alloc);
        let d = dict.as_dict();

        for i in 0..100u64 {
            d.set(Value::handle(HandleKind::Actor, i), Value::fixnum(i as i64), &mut alloc);
            d.set(Value::handle(HandleKind::TCPStream, i), Value::fixnum(-(i as i64)), &mut alloc);
            d.set(Value::fixnum(i as i64), Value::fixnum((i + 1000) as i64), &mut alloc);
        }
        assert_eq!(d.len(), 300);

        for i in 0..100u64 {
            assert_eq!(d.get(Value::handle(HandleKind::Actor, i)), Some(Value::fixnum(i as i64)));
            assert_eq!(d.get(Value::handle(HandleKind::TCPStream, i)), Some(Value::fixnum(-(i as i64))));
            assert_eq!(d.get(Value::fixnum(i as i64)), Some(Value::fixnum((i + 1000) as i64)));
        }

        assert_eq!(d.remove(Value::handle(HandleKind::Actor, 5)), Some(Value::fixnum(5)));
        assert!(!d.has(Value::handle(HandleKind::Actor, 5)));
        assert!(d.has(Value::handle(HandleKind::TCPStream, 5)));
        assert!(d.has(Value::fixnum(5)));
    }

    /// Backward-shift deletion must keep every remaining entry in a
    /// probe cluster reachable, including across table wrap-around,
    /// without leaving tombstones that cause unbounded growth
    #[test]
    fn remove_preserves_clusters_and_capacity()
    {
        let mut alloc = Alloc::new();
        let dict = Dict::with_capacity(8, &mut alloc);
        let d = dict.as_dict();

        // Populate to high load to force collisions and wrap-around
        for i in 0..500 {
            d.set(Value::fixnum(i), Value::fixnum(i * 10), &mut alloc);
        }
        assert_eq!(d.len(), 500);

        // Remove in an order that creates holes inside probe clusters
        for i in (0..500).step_by(2) {
            assert_eq!(d.remove(Value::fixnum(i)), Some(Value::fixnum(i * 10)));
            assert_eq!(d.remove(Value::fixnum(i)), None);
        }
        assert_eq!(d.len(), 250);

        for i in 0..500 {
            if i % 2 == 0 {
                assert_eq!(d.get(Value::fixnum(i)), None);
            } else {
                assert_eq!(d.get(Value::fixnum(i)), Some(Value::fixnum(i * 10)));
            }
        }

        // Repeated insert/remove churn must not grow the table
        let cap_before = d.capacity();
        for i in 1000..5000 {
            d.set(Value::fixnum(i), Value::fixnum(i), &mut alloc);
            assert_eq!(d.remove(Value::fixnum(i)), Some(Value::fixnum(i)));
        }
        assert_eq!(d.len(), 250);
        assert_eq!(d.capacity(), cap_before);

        // Remove the rest and verify the table is completely empty
        for i in (1..500).step_by(2) {
            assert_eq!(d.remove(Value::fixnum(i)), Some(Value::fixnum(i * 10)));
        }
        assert_eq!(d.len(), 0);
        assert_eq!(d.keys().count(), 0);
    }
}
