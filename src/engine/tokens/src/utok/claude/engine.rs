use std::collections::VecDeque;

use super::normalize::FrameParams;

#[inline]
const fn is_continuation(b: u8) -> bool {
  b & 0xc0 == 0x80
}

pub(crate) struct PieceMatcher {
  states: Vec<State>,
  edge_bytes: Vec<u8>,
  edge_targets: Vec<u32>,
  root_goto: [u32; 256],
  max_len: usize,
}

struct State {
  edge_start: u32,
  fail: u32,
  dict: u32,
  edge_count: u16,
  out_len: u16,
}

struct Builder {
  out_len: Vec<u16>,
  max_len: usize,
  edges: Vec<(u32, u8)>,
  path: Vec<u32>,
}

impl Builder {
  fn new(piece_count: usize) -> Self {
    Self {
      out_len: vec![0],
      max_len: 0,
      edges: Vec::with_capacity(piece_count * 2),
      path: vec![0],
    }
  }

  fn push_piece(&mut self, shared: usize, suffix: &[u8]) {
    self.path.truncate(shared + 1);
    let mut at = *self.path.last().expect("root state");
    for &b in suffix {
      let child = u32::try_from(self.out_len.len()).expect("state count fits u32");
      self.out_len.push(0);
      self.edges.push((at, b));
      self.path.push(child);
      at = child;
    }
    let len = shared + suffix.len();
    self.out_len[at as usize] = u16::try_from(len).expect("piece length fits u16");
    self.max_len = self.max_len.max(len);
  }

  fn freeze(self) -> PieceMatcher {
    let mut offsets = vec![0u32; self.out_len.len() + 1];
    for &(parent, _) in &self.edges {
      offsets[parent as usize] += 1;
    }
    let mut end = 0;
    for offset in &mut offsets {
      end += *offset;
      *offset = end;
    }
    let mut edge_bytes = vec![0u8; self.edges.len()];
    let mut edge_targets = vec![0u32; self.edges.len()];
    for ((parent, byte), child) in self.edges.into_iter().rev().zip((1..=end).rev()) {
      let offset = &mut offsets[parent as usize];
      *offset -= 1;
      let at = *offset as usize;
      edge_bytes[at] = byte;
      edge_targets[at] = child;
    }

    let states = self
      .out_len
      .into_iter()
      .enumerate()
      .map(|(i, out_len)| State {
        edge_start: offsets[i],
        edge_count: u16::try_from(offsets[i + 1] - offsets[i]).expect("byte fanout"),
        out_len,
        fail: 0,
        dict: 0,
      })
      .collect();
    let mut matcher = PieceMatcher {
      states,
      edge_bytes,
      edge_targets,
      root_goto: [0; 256],
      max_len: self.max_len,
    };
    matcher.link();
    matcher
  }
}

impl PieceMatcher {
  fn link(&mut self) {
    let mut queue: VecDeque<u32> = VecDeque::new();
    let root = &self.states[0];
    let (start, count) = (root.edge_start as usize, usize::from(root.edge_count));
    for i in start..start + count {
      let child = self.edge_targets[i];
      self.root_goto[usize::from(self.edge_bytes[i])] = child;
      queue.push_back(child);
    }
    while let Some(u) = queue.pop_front() {
      let fail = self.states[u as usize].fail;
      self.states[u as usize].dict = if self.states[fail as usize].out_len > 1 {
        fail
      } else {
        self.states[fail as usize].dict
      };
      let st = &self.states[u as usize];
      let (start, count) = (st.edge_start as usize, usize::from(st.edge_count));
      for i in start..start + count {
        let child = self.edge_targets[i];
        self.states[child as usize].fail = self.advance(fail, self.edge_bytes[i]);
        queue.push_back(child);
      }
    }
  }

  #[inline]
  fn goto(&self, state: u32, b: u8) -> Option<u32> {
    let st = &self.states[state as usize];
    let start = st.edge_start as usize;
    let end = start + usize::from(st.edge_count);
    let mut at = start;
    while at < end {
      let Some(block) = self.edge_bytes[at..].first_chunk::<16>() else {
        return self.edge_bytes[at..end]
          .iter()
          .position(|&e| e == b)
          .map(|i| self.edge_targets[at + i]);
      };
      let hits = block.map(|e| e == b);
      let hits = hits
        .into_iter()
        .enumerate()
        .fold(0u16, |mask, (i, hit)| mask | (u16::from(hit) << i));
      if hits != 0 {
        let i = at + hits.trailing_zeros() as usize;
        return (i < end).then(|| self.edge_targets[i]);
      }
      at += 16;
    }
    None
  }

  #[inline]
  fn advance(&self, state: u32, b: u8) -> u32 {
    let mut at = state;
    loop {
      if at == 0 {
        return self.root_goto[usize::from(b)];
      }
      if let Some(next) = self.goto(at, b) {
        return next;
      }
      at = self.states[at as usize].fail;
    }
  }

  #[inline]
  const fn matches(&self, state: u32) -> Matches<'_> {
    Matches {
      vocab: self,
      at: state,
    }
  }
}

struct Matches<'a> {
  vocab: &'a PieceMatcher,
  at: u32,
}

impl Iterator for Matches<'_> {
  type Item = usize;

  #[inline]
  fn next(&mut self) -> Option<usize> {
    loop {
      let st = &self.vocab.states[self.at as usize];
      let len = st.out_len;
      self.at = st.dict;
      if len > 0 {
        return Some(usize::from(len));
      }
      if self.at == 0 {
        return None;
      }
    }
  }
}

pub(crate) struct Tiler<'a> {
  core: &'a VocabCore,
  best: Vec<u32>,
  mask: usize,
  state: u32,
  end: usize,
  ch: [u8; 4],
  ch_len: usize,
  ch_need: usize,
}

impl Tiler<'_> {
  pub(crate) fn push(&mut self, bytes: &[u8]) {
    let core = self.core;
    let vocab = &core.vocab;
    let mask = self.mask;
    let best = &mut self.best[..=mask];
    let (mut state, mut end) = (self.state, self.end);
    let (mut ch, mut ch_len, mut ch_need) = (self.ch, self.ch_len, self.ch_need);
    for &b in bytes {
      state = vocab.advance(state, b);
      end += 1;
      if b.is_ascii() {
        let mut cost = best[(end - 1) & mask] + 1;
        for len in vocab.matches(state) {
          cost = cost.min(best[(end - len) & mask] + 1);
        }
        best[end & mask] = cost;
        continue;
      }
      if !is_continuation(b) {
        ch_len = 0;
        ch_need = match b {
          0xc0..=0xdf => 2,
          0xe0..=0xef => 3,
          _ => 4,
        };
      }
      ch[ch_len & 3] = b;
      ch_len += 1;
      if ch_len < ch_need {
        continue;
      }
      let mut cost = u32::MAX;
      let mut spelled = false;
      for len in vocab.matches(state) {
        cost = cost.min(best[(end - len) & mask] + 1);
        spelled |= len == ch_len;
      }
      if !spelled {
        cost = cost.min(best[(end - ch_len) & mask] + core.floor.cost_bytes(&ch[..ch_len]));
      }
      best[end & mask] = cost;
    }
    (self.state, self.end) = (state, end);
    (self.ch, self.ch_len, self.ch_need) = (ch, ch_len, ch_need);
  }

  pub(crate) fn finish(&self) -> u32 {
    self.best[self.end & self.mask]
  }
}

struct ByteFloor {
  tokens: Vec<u64>,
  max_len: usize,
}

#[inline]
fn pack_bytes(bs: &[u8]) -> u64 {
  bs.iter().fold(1u64, |acc, &b| (acc << 8) | u64::from(b))
}

impl ByteFloor {
  fn cost_bytes(&self, bs: &[u8]) -> u32 {
    let n = bs.len();
    let mut best = [0; char::MAX_LEN_UTF8 + 1];
    for i in 1..=n {
      best[i] = best[i - 1] + 1;
      let first = i.saturating_sub(self.max_len);
      for j in first..i - 1 {
        if best[j] + 1 < best[i] && self.tokens.binary_search(&pack_bytes(&bs[j..i])).is_ok() {
          best[i] = best[j] + 1;
        }
      }
    }
    best[n]
  }
}

struct Cursor<'a> {
  data: &'a [u8],
  pos: usize,
}

impl<'a> Cursor<'a> {
  fn take(&mut self, n: usize) -> &'a [u8] {
    let slice = &self.data[self.pos..self.pos + n];
    self.pos += n;
    slice
  }

  fn u8(&mut self) -> u8 {
    self.take(1)[0]
  }

  fn u16(&mut self) -> u16 {
    u16::from_le_bytes(self.take(2).try_into().expect("two bytes"))
  }

  fn u32(&mut self) -> u32 {
    u32::from_le_bytes(self.take(4).try_into().expect("four bytes"))
  }

  fn varint(&mut self) -> usize {
    let mut value = 0usize;
    let mut shift = 0u32;
    loop {
      let byte = self.u8();
      value |= usize::from(byte & 0x7f) << shift;
      if byte & 0x80 == 0 {
        return value;
      }
      shift += 7;
      assert!(shift < 32, "ctok varint overflow");
    }
  }
}

pub(crate) struct VocabCore {
  pub(crate) message_overhead: u32,
  pub(crate) fold_quotes: bool,
  pub(crate) allcaps_min: Option<usize>,
  vocab: PieceMatcher,
  newline_ladder: Vec<u32>,
  floor: ByteFloor,
}

impl VocabCore {
  pub(crate) fn parse(blob: &[u8]) -> Self {
    let mut cur = Cursor { data: blob, pos: 0 };
    assert_eq!(cur.take(4), b"CTOK", "bad ctok vocabulary magic");
    assert_eq!(cur.u8(), 2, "unsupported ctok vocabulary version");
    let fold_quotes = cur.u8() & 1 != 0;
    let message_overhead = u32::from(cur.u8());
    let allcaps_byte = cur.u8();
    let allcaps_min = (allcaps_byte != 0).then_some(usize::from(allcaps_byte));
    let byte_token_count = usize::from(cur.u16());
    let piece_count = cur.u32();

    let mut tokens = Vec::with_capacity(byte_token_count);
    let mut max_len = 1usize;
    for _ in 0..byte_token_count {
      let len = usize::from(cur.u8());
      assert!((1..=4).contains(&len), "byte token out of range: {len}");
      max_len = max_len.max(len);
      tokens.push(pack_bytes(cur.take(len)));
    }

    let mut builder = Builder::new(piece_count as usize);
    let mut newline_ladder = Vec::new();
    let mut scratch: Vec<u8> = Vec::with_capacity(64);
    for _ in 0..piece_count {
      let shared = cur.varint();
      let suffix_len = cur.varint();
      assert!(
        shared <= scratch.len(),
        "ctok pieces should be front-coded in order"
      );
      scratch.truncate(shared);
      let suffix = cur.take(suffix_len);
      scratch.extend_from_slice(suffix);
      builder.push_piece(shared, suffix);
      assert!(
        !scratch.is_empty() && std::str::from_utf8(&scratch).is_ok(),
        "ctok piece should be nonempty UTF-8"
      );
      if scratch.iter().all(|&b| b == b'\n') {
        newline_ladder.push(u32::try_from(scratch.len()).expect("piece length fits u32"));
      }
    }
    assert_eq!(cur.pos, blob.len(), "trailing ctok vocabulary bytes");
    newline_ladder.sort_unstable();
    tokens.sort_unstable();

    Self {
      message_overhead,
      fold_quotes,
      allcaps_min,
      vocab: builder.freeze(),
      newline_ladder,
      floor: ByteFloor { tokens, max_len },
    }
  }

  pub(crate) fn tiler(&self) -> Tiler<'_> {
    let mask = (self.vocab.max_len.max(4) + 1).next_power_of_two() - 1;
    Tiler {
      core: self,
      best: vec![0; mask + 1],
      mask,
      state: 0,
      end: 0,
      ch: [0; 4],
      ch_len: 0,
      ch_need: 0,
    }
  }

  pub(crate) fn ladder_tail_cost(&self, n_tail: usize, appended: usize) -> u32 {
    if n_tail == 0 {
      return 0;
    }
    let m = n_tail + appended;
    let mask = (self.newline_ladder.last().map_or(1, |&l| l as usize) + 1).next_power_of_two() - 1;
    let mut best = vec![0u32; mask + 1];
    for end in 1..=m {
      let mut cost = best[(end - 1) & mask] + 1;
      for &len in &self.newline_ladder {
        let len = len as usize;
        if len > end {
          break;
        }
        cost = cost.min(best[(end - len) & mask] + 1);
      }
      best[end & mask] = cost;
    }
    best[m & mask] - 1
  }

  pub(crate) const fn frame_params(&self) -> FrameParams {
    FrameParams {
      message_overhead: self.message_overhead,
      fold_quotes: self.fold_quotes,
      allcaps_min: self.allcaps_min,
      frame_bow: true,
      appended_newlines: Some(2),
    }
  }
}
