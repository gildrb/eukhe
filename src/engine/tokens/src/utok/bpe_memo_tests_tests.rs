use super::*;

/// The table check is the only guard against another table's entry in
/// the probed slot: the table id also feeds the slot hash, so two tables
/// rarely share a slot for one key, and only a planted entry reaches it.
#[test]
fn other_tables_entry_in_the_probed_slot_is_recounted() {
  let bytes =
    crate::utok::compile::build(&zstd::encode_all(&b"UTOK1\n\0\0\0\0"[..], 0).unwrap()).unwrap();
  let table = RankTable::parse(&bytes);
  let key = pack(b"abab").unwrap();
  let mut memo = PieceMemo::new(4);
  *memo.slot(key, table.id) = MemoSlot {
    key,
    table: table.id.wrapping_add(1),
    count: 999,
  };
  // No merges: four single-byte tokens.
  assert_eq!(table.count_piece(b"abab", &mut memo), 4);
  assert_eq!(table.count_piece(b"abab", &mut memo), 4);
}
