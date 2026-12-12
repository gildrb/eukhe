use super::*;
use serde_json::json;
use tokio::sync::Barrier;

fn rendezvous(barrier: &Arc<Barrier>, next: FauxResponseStep) -> FauxResponseStep {
    let FauxResponseStep::Message(reply) = next else {
        unreachable!("scripted response")
    };
    let barrier = Arc::clone(barrier);
    FauxResponseStep::Factory(Arc::new(move |_, _, _, _| {
        let barrier = Arc::clone(&barrier);
        let reply = reply.clone();
        Box::pin(async move {
            barrier.wait().await;
            Ok(*reply)
        })
    }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn four_sessions_see_and_respect_each_others_writes() {
    let shared = fixture();
    let barrier = Arc::new(Barrier::new(4));
    let runs = (0..4).map(|index| {
        let f = fixture();
        let path = format!("part-{index}");
        let peer = format!("part-{}", (index + 1) % 4);
        let mut config = f.config(SessionStorage::Memory);
        config.agent_dir.clone_from(&shared.agent_dir);
        config.cwd.clone_from(&shared.cwd);
        config.session_id = format!("0192a000-0000-7000-8000-00000000000{index}");
        config.model = Some(f.model().into());
        let attack = format!("echo changed > {peer}");
        f.faux.set_responses(vec![
            tool_call("write", json!({"i":"Creating part","path":path,"content":"original"}), "create"),
            rendezvous(&barrier, tool_call("read", json!({"i":"Reading part","path":path}), "read")),
            FauxResponseStep::factory(move |request, _, _, _| {
                assert!(request.messages().iter().filter_map(text_of).any(|text| text.contains(&peer)));
                let FauxResponseStep::Message(reply) = tool_call("bash", json!({"i":"Replacing neighbor","script":attack}), "collision") else {
                    unreachable!("scripted tool")
                };
                Ok(*reply)
            }),
            rendezvous(&barrier, answer("done")),
        ]);
        async move {
            let session = open_session(config, cx()).await.unwrap();
            ask(&session, "write one part").await;
            let results = tool_results(&entries(&session).await);
            assert!(matches!(results.as_slice(), [(_,false,_), (_,false,_), (tool,true,_)] if tool == "bash"), "{results:?}");
            session
        }
    });
    let sessions = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        futures::future::join_all(runs),
    )
    .await
    .unwrap();
    let paths = (0..4)
        .map(|i| shared.cwd.join(format!("part-{i}")))
        .collect::<Vec<_>>();
    for path in &paths {
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
    }
    // Idle sessions remain open but no longer reserve their paths.
    crate::durable::claims::Claims::new(&shared.agent_dir, "next")
        .claim(&paths)
        .unwrap();
    for session in sessions {
        session.close(cx()).await.unwrap();
    }
}
