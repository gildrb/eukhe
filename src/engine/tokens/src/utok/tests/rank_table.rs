use crate::utok::bpe::{PieceMemo, RankTable};
use crate::utok::compile;

#[test]
fn parses_empty_slots_duplicate_entries_and_short_long_boundaries() {
  let mut tokens: Vec<Vec<u8>> = (0..=255).map(|byte| vec![byte]).collect();
  tokens.extend((0..=255).map(|byte| vec![b'a', byte]));
  tokens.extend((0..=255).map(|byte| vec![byte; 16]));
  tokens.push(vec![b'z'; 15]);
  tokens.push(vec![b'z'; 128]);
  tokens.resize(tokens.len() + 4096, Vec::new());
  tokens.push(b"abc".to_vec());
  tokens.push(b"abc".to_vec());

  let index = encode_tokens(&tokens);
  let table = RankTable::parse(&index);

  for (rank, token) in tokens.iter().enumerate().take(tokens.len() - 1) {
    if !token.is_empty() && token != b"abc" {
      assert_eq!(table.rank(token), Some(u32::try_from(rank).unwrap()));
    }
  }
  let abc_rank = u32::try_from(tokens.len() - 1).unwrap();
  assert_eq!(table.rank(b"abc"), Some(abc_rank));
  assert_eq!(table.rank(b""), None);
  let mut empty = Vec::new();
  table.encode_piece(b"", &mut empty);
  assert_eq!(empty, Vec::<u32>::new());
  PieceMemo::with(0, |memo| {
    assert_eq!(table.count_piece(b"", memo), 0);
    assert_eq!(table.merge_count(b""), 0);
  });
  assert_eq!(table.rank(b"acb"), None);
  assert_eq!(table.max_token_len, 128);
  let mut encoded = Vec::new();
  table.encode_piece(b"abca", &mut encoded);
  assert_eq!(encoded, [abc_rank, u32::from(b'a')]);
  assert_eq!(
    PieceMemo::with(4, |memo| table.count_piece(b"abca", memo)),
    2
  );
}

#[test]
fn overlapping_equal_rank_pairs_leave_the_last_byte_unmerged() {
  let bytes = encode_tokens(&[b"a".to_vec(), b"aa".to_vec()]);
  let table = RankTable::parse(&bytes);
  for len in [47, 127, 129, 131, 255, 257, 259] {
    let piece = &[b'a'; 259][..len];
    let mut ids = Vec::new();
    table.encode_piece(piece, &mut ids);
    let mut expected = vec![1; len / 2];
    expected.push(0);
    assert_eq!(ids, expected);
    assert_eq!(table.merge_count(piece) as usize, expected.len());
  }
}

#[test]
fn newly_available_pairs_outrank_their_neighbors_on_both_sides() {
  let bytes = encode_tokens(&[
    b"abcd".to_vec(),
    b"abc".to_vec(),
    b"bc".to_vec(),
    b"da".to_vec(),
    b"a".to_vec(),
    b"d".to_vec(),
  ]);
  let table = RankTable::parse(&bytes);
  for n in [32, 33, 64, 65] {
    let piece = b"abcd".repeat(n);
    let mut ids = Vec::new();
    table.encode_piece(&piece, &mut ids);
    assert_eq!(ids, vec![0; n]);
    assert_eq!(table.merge_count(&piece) as usize, n);
  }
}

#[test]
fn piece_memo_keeps_tables_apart() {
  let bytes: Vec<Vec<u8>> = (0..=255).map(|byte| vec![byte]).collect();
  let mut with_ab = bytes.clone();
  with_ab.push(b"ab".to_vec());
  let with_ab = encode_tokens(&with_ab);
  let bytes = encode_tokens(&bytes);
  let merges = RankTable::parse(&with_ab);
  let bytes_only = RankTable::parse(&bytes);

  PieceMemo::with(4, |memo| {
    for _ in 0..2 {
      assert_eq!(merges.count_piece(b"abab", memo), 2);
      assert_eq!(bytes_only.count_piece(b"abab", memo), 4);
      assert_eq!(merges.merge_count(b"ab"), 1);
      assert_eq!(bytes_only.merge_count(b"ab"), 2);
    }
  });
}

#[test]
fn inline_keys_preserve_zero_bytes_and_distinguish_lengths() {
  let keys = [b"abc".to_vec(), b"abc\0".to_vec(), b"abc\xff".to_vec()];
  let bytes = encode_tokens(&keys);
  let ranks = RankTable::parse(&bytes);
  assert_eq!(ranks.rank(b"abc"), Some(0));
  assert_eq!(ranks.rank(b"abc\0"), Some(1));
  assert_eq!(ranks.rank(b"abc\xff"), Some(2));
  assert_eq!(ranks.rank(b"abc\x01"), None);
}

#[test]
fn shared_prefix_and_suffix_do_not_hide_the_middle() {
  let mut key = vec![b'x'; 512];
  let mut other = key.clone();
  other[250] = b'y';
  let bytes = encode_tokens(&[key.clone(), other.clone(), key.clone()]);
  let ranks = RankTable::parse(&bytes);
  assert_eq!(ranks.rank(&key), Some(2));
  assert_eq!(ranks.rank(&other), Some(1));
  key[250] = b'z';
  assert_eq!(ranks.rank(&key), None);
}

#[test]
fn malformed_vocabularies_fail_at_build_time() {
  for raw in [
    b"UTOK1\n\x01\0\0\0\x02a".as_slice(),
    b"UTOK1\n\x01\0\0\0\x80\x08",
    b"UTOK1\n\0\0\0\0x",
    b"UTOK1\n\x01\0\x40\0",
  ] {
    let blob = zstd::encode_all(raw, 0).unwrap();
    assert_eq!(
      compile::build(&blob).unwrap_err().kind(),
      std::io::ErrorKind::InvalidData
    );
  }
}

fn encode_tokens(tokens: &[Vec<u8>]) -> Vec<u8> {
  let mut raw = b"UTOK1\n".to_vec();
  raw.extend(u32::try_from(tokens.len()).unwrap().to_le_bytes());
  for token in tokens {
    let mut len = token.len();
    while len >= 0x80 {
      raw.push((len as u8 & 0x7f) | 0x80);
      len >>= 7;
    }
    raw.push(len as u8);
    raw.extend(token);
  }
  compile::build(&zstd::encode_all(raw.as_slice(), 0).unwrap()).unwrap()
}
