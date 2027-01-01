const WORDS: [&str; 26] = [
  "add and about after again against all already also always analyze another any anything approach apply architecture are around as ask at audit automatically available avoid",
  "build be because before behavior being below best better between both branch break broken browser bug bugs but by",
  "can change check code could changes compare complete continue create call case cases cause clean clear client command commands commit component configuration confirm connection consider context correct currently custom",
  "do does debug describe design difference documentation dependencies data database default delete details did different directory document doing done download during",
  "explain error errors each earlier edge editor else end ensure environment especially every everything exactly example examples existing expect expected explore export extract",
  "fix for find file files failing failed failure failures first from function functions feature features following format full further fast faster few final flow focus framework frontend",
  "generate get give go good group general going guide",
  "how hello help have here handle happens has had history home however",
  "implement in is it if improve include implementation issue issues into install input inside instead investigate identify interface integration information its important instructions interesting",
  "just job join",
  "keep know kind keyboard",
  "look like list local last latest leave less let library line lines load logic long logs",
  "make me more my main message messages missing model move much must many migration minimal module multiple",
  "need new not now name next no nothing number necessary never network normal",
  "of on or only other out output one open order options our over optimize original",
  "please project problem performance plan provide prompt pull package patch path process program page possible previous print public purpose push put preserve prevent production progress proposal predict prediction predictive",
  "question quick query",
  "run review refactor remove read repository request report return results resolve reproduce root reason recent regression related replace required requirements response right running really release retry rewrite",
  "show should summarize some see setup start support same session system simple small source steps sure search second section send server set settings solution state stop string structure suggest summary still script specific simplify save something",
  "the this to test tests that these there then they type testing terminal text time tool tools task take tell their them those through together too try today track trace typing",
  "update use using user understand until unit under used users usage",
  "verify version value validate view",
  "what why with write work when where we would want which way will without working wrong was well while warning world works whether",
  "xml",
  "you your yes yet",
  "zero",
];

const PHRASES: &[&str] = &[
  "can you help me",
  "could you please",
  "please explain how",
  "how does this work",
  "what is the difference between",
  "why is this happening",
  "run the tests",
  "run the command",
  "fix the failing tests",
  "find the root cause",
  "write unit tests",
  "review the changes",
  "make sure that",
  "update the documentation",
  "let me know",
  "help me understand",
  "step by step",
  "hello world",
  "please review the changes",
  "please run the tests",
  "explain the error",
  "check the logs",
  "show me how",
  "tell me about",
  "add a test",
  "help me with",
  "how do I",
  "what does this mean",
  "is there a way",
  "i want to",
  "i need help",
  "i would like to",
  "let us know",
  "take a look",
];

pub(super) fn starts_phrase(word: &str) -> bool {
  word.len() >= 3
    && PHRASES.iter().any(|phrase| {
      phrase
        .split_once(' ')
        .is_some_and(|(first, _)| first.eq_ignore_ascii_case(word))
    })
}

pub(super) fn continuation(before: &str, prefix: &str) -> Option<&'static str> {
  if !before.ends_with(' ') {
    return None;
  }
  PHRASES.iter().find_map(|phrase| {
    let tail = phrase.strip_prefix(before)?;
    tail
      .split_ascii_whitespace()
      .next()?
      .strip_prefix(prefix)
      .filter(|word| !word.is_empty())
  })
}

pub(super) fn suffix(before: &str, prefix: &str) -> Option<&'static str> {
  let first = prefix.bytes().next()?.checked_sub(b'a')?;
  let words = WORDS.get(usize::from(first))?;
  let mut best = words
    .split_ascii_whitespace()
    .find(|word| word.starts_with(prefix));
  let mut matched = 0;
  if !before.is_empty() {
    for &phrase in PHRASES {
      for (offset, word) in super::words(phrase) {
        if offset == 0 || !word.starts_with(prefix) {
          continue;
        }
        let count = super::context(before, &phrase[..offset]);
        if count > matched {
          best = Some(word);
          matched = count;
          if count == 2 {
            return word.strip_prefix(prefix);
          }
        }
      }
    }
  }
  best?.strip_prefix(prefix)
}
