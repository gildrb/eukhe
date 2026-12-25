use super::*;
use serde_json::json;

fn written(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Value>) -> Vec<Value> {
  let mut frames = Vec::new();
  while let Ok(frame) = rx.try_recv() {
    frames.push(frame);
  }
  frames
}

#[tokio::test]
async fn armed_outputs_buffer_until_the_flush() {
  let (writer, mut rx) = LineWriter::channel();
  let outputs = ConnectionOutputs::new(writer.clone());
  outputs.write(json!({ "n": 1 }));
  outputs.arm();
  outputs.write_all(vec![json!({ "n": 2 }), json!({ "n": 3 })]);
  writer.write(json!({ "response": true }));
  outputs.flush();
  outputs.write(json!({ "n": 4 }));
  assert_eq!(
    written(&mut rx),
    vec![
      json!({ "n": 1 }),
      json!({ "response": true }),
      json!({ "n": 2 }),
      json!({ "n": 3 }),
      json!({ "n": 4 }),
    ]
  );
}
