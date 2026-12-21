//! Entirely offline: temporary Git repositories, real tool execution and scripted AI frames.
//! No test connects Channel, runs chrome-use or opens ChatGPT.
use super::{state::*, *};
use crate::{
    cli::{Cli, Command},
    protocol::ToolCall,
    tools::workspace_io::{self as io, Temp},
};
use clap::Parser;
use serde_json::json;
use std::{fs, path::Path};

fn git(root: &Path, args: &[&str]) -> String {
    worktrees::git_text(root, args).unwrap()
}
fn repo() -> Temp {
    let t = Temp::new();
    git(&t.0, &["init"]);
    fs::write(t.0.join("base.txt"), "base\n").unwrap();
    git(&t.0, &["add", "base.txt"]);
    git(
        &t.0,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-m",
            "fixture baseline",
        ],
    );
    t
}
fn op(root: &Path, n: u8) -> Operation {
    Operation::new(root, "Fixture coding task".into(), n).unwrap()
}
fn task(op: &mut Operation, title: &str, deps: Vec<String>) -> String {
    op.create_task(title.into(), title.into(), deps, vec![])
        .unwrap()
}
fn result(t: &mut Task) {
    t.status = Status::Review;
    t.result = Some(TaskResult {
        summary: "fixture output".into(),
        tests: vec!["offline fixture assertions passed".into()],
        ..TaskResult::default()
    });
}

#[test]
fn count_semantics_cli_and_capacity() {
    for n in 1..=5 {
        let mut op = op(Path::new("fixture"), n);
        assert_eq!(op.agents.len(), 1);
        for i in 1..n {
            assert_eq!(
                op.register(format!("Worker {i}"), "coding".into()).unwrap(),
                format!("worker-{i}")
            );
        }
        assert_eq!(op.agents.len(), n as usize);
        assert!(op.register("extra".into(), "x".into()).is_err());
        let cli = Cli::try_parse_from(["chatgpt-use", "run", "task", "--agents", &n.to_string()])
            .unwrap();
        let Command::Run(args) = cli.command else {
            panic!()
        };
        assert_eq!(args.agents, n);
    }
    for n in ["0", "6", "10", "256", "-1", "x"] {
        assert!(Cli::try_parse_from(["chatgpt-use", "run", "task", "--agents", n]).is_err());
    }
    let cli = Cli::try_parse_from(["chatgpt-use", "run", "task"]).unwrap();
    let Command::Run(args) = cli.command else {
        panic!()
    };
    assert_eq!(args.agents, 1);
    let t = Temp::new();
    let result = execute(
        "multi_agent_start",
        &json!({"task":"small edit"}),
        &t.0,
        true,
        crate::cli::PermissionMode::Safe,
    )
    .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result).unwrap()["total_agents"],
        1
    );
    assert!(fs::read_dir(&t.0).unwrap().next().is_none());
}

#[test]
fn schemas_profiles_and_recursion_are_enforced() {
    let specs = crate::tools::builtin_specs();
    for name in NAMES {
        assert_eq!(
            specs.iter().filter(|s| s.name == *name).count(),
            1,
            "{name}"
        );
        assert!(
            !crate::tools::is_read_only(name),
            "{name} must be full-profile"
        );
    }
    for name in [
        "register_agent",
        "multi_agent_start",
        "assign_task",
        "merge_worker_result",
        "approve_worker_action",
        "cleanup_agent_worktree",
    ] {
        assert!(!worker_allowed(name));
    }
    assert!(worker_allowed("apply_patch"));
    assert!(worker_allowed("run_tests"));
    assert!(worker_allowed("send_agent_message"));
    let t = Temp::new();
    for invalid in [
        json!({"task":"x","total_agents":6}),
        json!({"task":"x","total_agents":0}),
        json!({"task":"x","total_agents":2.5}),
        json!({"task":"x","total_agents":256}),
        json!({"task":"x","from":"manager"}),
    ] {
        assert!(execute(
            "multi_agent_start",
            &invalid,
            &t.0,
            true,
            crate::cli::PermissionMode::Safe
        )
        .is_err());
    }
}

#[test]
fn dependencies_assignment_failure_retries_and_readiness() {
    let mut op = op(Path::new("fixture"), 3);
    let a = op.register("A".into(), "code".into()).unwrap();
    let b = op.register("B".into(), "test".into()).unwrap();
    let first = task(&mut op, "api", vec![]);
    let second = task(&mut op, "client", vec![first.clone()]);
    assert!(op
        .create_task("cycle".into(), "x".into(), vec!["missing".into()], vec![])
        .is_err());
    op.assign(&first, &a).unwrap();
    op.assign(&second, &b).unwrap();
    assert!(op.ready(&op.tasks[&first]));
    assert!(!op.ready(&op.tasks[&second]));
    op.tasks.get_mut(&first).unwrap().status = Status::Review;
    assert!(!op.ready(&op.tasks[&second]));
    op.tasks.get_mut(&first).unwrap().status = Status::Done;
    assert!(op.ready(&op.tasks[&second]));
    for attempt in 1..=3 {
        let t = op.tasks.get_mut(&second).unwrap();
        t.status = Status::Failed;
        t.attempts = attempt;
        assert_eq!(op.restart(&second).is_ok(), attempt < 3);
    }
    let extra = task(&mut op, "extra", vec![]);
    assert!(op.assign(&extra, &b).is_err());
    assert!(op
        .create_task(
            "reserved".into(),
            "x".into(),
            vec![],
            vec!["internal:ai-worker-slot:0".into()]
        )
        .is_err());
}

#[test]
fn messages_have_controller_identity_task_association_and_read_state() {
    let mut op = op(Path::new("fixture"), 2);
    let a = op.register("A".into(), "coding".into()).unwrap();
    let t = task(&mut op, "one", vec![]);
    let id = op
        .message("manager", &a, Some(t.clone()), "instruction", "do the task")
        .unwrap();
    assert_eq!(op.inbox(&a, false)[0].message_id, id);
    assert_eq!(op.inbox(&a, true)[0].task_id, Some(t.clone()));
    assert!(op.inbox(&a, true).is_empty());
    op.message(&a, "manager", Some(t), "question", "which contract?")
        .unwrap();
    assert_eq!(op.inbox("manager", true)[0].from, a);
    assert!(op.message("forged", "manager", None, "info", "x").is_err());
    assert!(op
        .message("manager", &a, None, "info", &"x".repeat(8193))
        .is_err());
    op.messages.clear();
    for _ in 0..500 {
        op.message("manager", &a, None, "info", "x").unwrap();
    }
    assert!(op.message("manager", &a, None, "info", "full").is_err());
    op.inbox(&a, true);
    op.message("manager", &a, None, "info", "bounded").unwrap();
    assert_eq!(op.messages.len(), 500);
}

#[test]
fn persistence_locks_and_crash_recovery_preserve_work() {
    let temp = Temp::new();
    let root = Temp::new();
    let store = Store::open(&temp.0, &root.0).unwrap();
    assert!(Store::open(&temp.0, &root.0).is_err());
    let mut op = op(&root.0, 2);
    let a = op.register("A".into(), "coding".into()).unwrap();
    let id = task(&mut op, "task", vec![]);
    op.assign(&id, &a).unwrap();
    op.tasks.get_mut(&id).unwrap().worktree = Some(temp.0.join("preserved"));
    op.tasks.get_mut(&id).unwrap().status = Status::Working;
    op.agents.get_mut(&a).unwrap().status = Status::Working;
    op.message(&a, "manager", Some(id.clone()), "progress", "edited module")
        .unwrap();
    store.save(&op).unwrap();
    drop(store);
    let store = Store::open(&temp.0, &root.0).unwrap();
    let loaded = store.load().unwrap().unwrap();
    assert_eq!(loaded.tasks[&id].status, Status::Failed);
    assert_eq!(loaded.agents[&a].status, Status::Failed);
    assert_eq!(loaded.tasks[&id].worktree, op.tasks[&id].worktree);
    assert_eq!(loaded.messages.len(), 1);
    assert_eq!(loaded.total_agents, 2);
}

#[test]
fn resource_contention_ports_handoff_and_ownership() {
    let t = Temp::new();
    let mut locks = resources::Locks::at(t.0.clone());
    let mut other = resources::Locks::at(t.0.clone());
    assert!(locks.acquire("one", "android-device:shared").unwrap());
    assert!(!locks.acquire("two", "android-device:shared").unwrap());
    assert!(!other
        .acquire("other-service", "android-device:shared")
        .unwrap());
    assert!(!locks
        .acquire_all("two", &["port:8081".into(), "android-device:shared".into()])
        .unwrap());
    assert!(locks.acquire("three", "port:8081").unwrap());
    assert!(locks.release("two", "android-device:shared").is_err());
    locks.release_owner("one");
    assert!(other
        .acquire("other-service", "android-device:shared")
        .unwrap());
    let p = locks.port("one").unwrap();
    assert!(std::net::TcpListener::bind(("127.0.0.1", p)).is_err());
    assert!(locks.handoff("two", p).is_err());
    locks.handoff("one", p).unwrap();
    let socket = std::net::TcpListener::bind(("127.0.0.1", p)).unwrap();
    assert!(!other.acquire("other", &format!("port:{p}")).unwrap());
    drop(socket);
    locks.release_owner("one");
    assert!(other.acquire("other", &format!("port:{p}")).unwrap());
    for name in [
        "tap",
        "install_apk",
        "swipe",
        "screenshot_ui",
        "clear_app_data",
    ] {
        assert_eq!(
            resources::tool_resource(name),
            Some("android-device:shared")
        );
    }
    for name in ["open_page", "click_element", "close_page"] {
        assert_eq!(resources::tool_resource(name), Some("browser:automation"));
    }
}

#[test]
fn smoke_two_workers_isolated_reviewed_integrated_and_validated_offline() {
    let repo = repo();
    let storage = Temp::new();
    let root = repo.0.canonicalize().unwrap();
    let store = Store::open(&storage.0, &root).unwrap();
    // A pre-existing staged human change is copied to both workers but never
    // becomes worker-owned output, and its index bytes remain untouched.
    fs::write(root.join("human.txt"), "user change").unwrap();
    git(&root, &["add", "human.txt"]);
    let index = fs::read(root.join(".git/index")).unwrap();
    let mut op = op(&root, 3);
    let a = op.register("A".into(), "module A".into()).unwrap();
    let b = op.register("B".into(), "module B".into()).unwrap();
    let first = task(&mut op, "module A", vec![]);
    let second = task(&mut op, "module B", vec![]);
    op.assign(&first, &a).unwrap();
    op.assign(&second, &b).unwrap();
    for id in [&first, &second] {
        worktrees::create(
            &root,
            &store.dir,
            &op.operation_id,
            op.tasks.get_mut(id).unwrap(),
        )
        .unwrap();
    }
    let ta = op.tasks[&first].worktree.clone().unwrap();
    let tb = op.tasks[&second].worktree.clone().unwrap();
    assert_ne!(ta, tb);
    assert_ne!(op.tasks[&first].branch, op.tasks[&second].branch);
    assert_eq!(
        fs::read_to_string(ta.join("human.txt")).unwrap(),
        "user change"
    );
    let write = |dir: &Path, path: &str, content: &str| {
        let out = crate::tools::execute(
            &ToolCall {
                id: "fixture".into(),
                name: "write_file".into(),
                input: json!({"path":path,"content":content}),
            },
            dir,
            true,
            crate::cli::PermissionMode::Safe,
        );
        assert!(out.ok, "{}", out.content);
    };
    std::thread::scope(|scope| {
        scope.spawn(|| write(&ta, "a.txt", "module A\n"));
        scope.spawn(|| write(&tb, "b.txt", "module B\n"));
    });
    assert!(!ta.join("b.txt").exists());
    assert!(!tb.join("a.txt").exists());
    assert!(!root.join("a.txt").exists());
    for id in [&first, &second] {
        let t = op.tasks.get_mut(id).unwrap();
        result(t);
        assert!(merge::integrate(&root, &store.dir, t).is_err());
        let review = merge::review(&store.dir, t, "inspect").unwrap();
        assert_eq!(review["files"].as_array().unwrap().len(), 1);
        merge::review(&store.dir, t, "accept").unwrap();
        assert_eq!(
            merge::integrate(&root, &store.dir, t).unwrap()["merged"],
            true
        );
    }
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "module A\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("b.txt")).unwrap(),
        "module B\n"
    );
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    git(&root, &["diff", "--check"]);
    store.save(&op).unwrap();
    assert_eq!(
        store.load().unwrap().unwrap().tasks[&first].status,
        Status::Done
    );
    for id in [&first, &second] {
        worktrees::cleanup(&root, &store.dir, op.tasks.get_mut(id).unwrap(), false).unwrap();
    }
    assert!(!ta.exists());
    assert!(!tb.exists());
}

#[test]
fn conflicts_are_atomic_review_fingerprints_and_failure_cleanup_preserve_files() {
    let repo = repo();
    let storage = Temp::new();
    let store = Store::open(&storage.0, &repo.0).unwrap();
    let mut op = op(&repo.0, 2);
    let id = task(&mut op, "change", vec![]);
    let t = op.tasks.get_mut(&id).unwrap();
    worktrees::create(&repo.0, &store.dir, &op.operation_id, t).unwrap();
    let tree = t.worktree.clone().unwrap();
    fs::write(tree.join("base.txt"), "worker\n").unwrap();
    fs::write(tree.join("new.txt"), "new\n").unwrap();
    result(t);
    assert!(worktrees::cleanup(&repo.0, &store.dir, t, false).is_err());
    assert!(tree.exists());
    merge::review(&store.dir, t, "accept").unwrap();
    fs::write(tree.join("new.txt"), "newer\n").unwrap();
    assert!(merge::integrate(&repo.0, &store.dir, t).is_err());
    merge::review(&store.dir, t, "accept").unwrap();
    fs::write(repo.0.join("base.txt"), "human concurrent\n").unwrap();
    let out = merge::integrate(&repo.0, &store.dir, t).unwrap();
    assert_eq!(out["merged"], false);
    assert!(!repo.0.join("new.txt").exists());
    assert_eq!(
        fs::read_to_string(repo.0.join("base.txt")).unwrap(),
        "human concurrent\n"
    );
    // Intentional manager resolution: make the conflict match the reviewed result, then retry.
    fs::write(repo.0.join("base.txt"), "worker\n").unwrap();
    assert_eq!(
        merge::integrate(&repo.0, &store.dir, t).unwrap()["merged"],
        true
    );
    fs::write(tree.join("unreviewed.txt"), "keep me").unwrap();
    assert!(worktrees::cleanup(&repo.0, &store.dir, t, false).is_err());
    assert!(tree.exists());
    worktrees::cleanup(&repo.0, &store.dir, t, true).unwrap();
}

#[test]
fn logs_are_bounded_and_do_not_include_tool_payloads() {
    let mut op = op(Path::new("fixture"), 2);
    let id = op.register("A".into(), "coding".into()).unwrap();
    for _ in 0..300 {
        op.agents.get_mut(&id).unwrap().event("x".repeat(2048));
    }
    assert_eq!(op.agents[&id].log.len(), 200);
    assert_eq!(op.agents[&id].log[0].text.len(), 1024);
    assert!(io::timestamp() > 0);
}

struct Fixture {
    root: Temp,
    _storage: Temp,
    identity: Identity,
    tree: std::path::PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = repo();
        let storage = Temp::new();
        let canonical = root.0.canonicalize().unwrap();
        let store = Store::open(&storage.0, &canonical).unwrap();
        let mut op = op(&canonical, 2);
        let agent = op.register("A".into(), "coding".into()).unwrap();
        let id = task(&mut op, "fixture task", vec![]);
        op.assign(&id, &agent).unwrap();
        worktrees::create(
            &canonical,
            &store.dir,
            &op.operation_id,
            op.tasks.get_mut(&id).unwrap(),
        )
        .unwrap();
        let t = op.tasks.get_mut(&id).unwrap();
        t.status = Status::Working;
        t.attempts = 1;
        let tree = t.worktree.clone().unwrap();
        op.agents.get_mut(&agent).unwrap().status = Status::Working;
        let identity = Identity {
            root: canonical.clone(),
            operation: op.operation_id.clone(),
            agent,
            task: id,
        };
        store.save(&op).unwrap();
        manager::registry().lock().unwrap().sessions.insert(
            canonical,
            manager::Session {
                store,
                op,
                model: Default::default(),
                auto_approve: true,
                perm: crate::cli::PermissionMode::Safe,
                running: Default::default(),
                validation_runs: Default::default(),
                owned_processes: Default::default(),
            },
        );
        Self {
            root,
            _storage: storage,
            identity,
            tree,
        }
    }
    fn call(&self, name: &str, input: serde_json::Value) -> crate::protocol::ToolResult {
        execute_worker(
            self.identity.clone(),
            &self.tree,
            &ToolCall {
                id: "fixture-call".into(),
                name: name.into(),
                input,
            },
            crate::cli::PermissionMode::Safe,
        )
    }
    fn manager(&self, name: &str, input: serde_json::Value) -> io::Result<serde_json::Value> {
        manager::execute(
            name,
            &input,
            &self.root.0,
            true,
            crate::cli::PermissionMode::Safe,
        )
    }
    fn launch(&self) -> worker::Launch {
        worker::Launch {
            identity: self.identity.clone(),
            cwd: self.tree.clone(),
            task: "fixture".into(),
            model: Default::default(),
            auto_approve: true,
            perm: crate::cli::PermissionMode::Safe,
            attempt: 1,
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(mut s) = manager::registry()
            .lock()
            .unwrap()
            .sessions
            .remove(&self.identity.root)
        {
            let _ = manager::stop_task(&mut s, &self.identity.task, Status::Cancelled);
        }
    }
}

#[test]
fn scheduler_capacity_all_counts_and_global_limit() {
    for total in 1..=5 {
        for local in 0..=6 {
            for global in local..=6 {
                let available = scheduler::capacity(total, local, global);
                assert!(available <= 4);
                assert!(available + local <= (total as usize - 1).max(local));
                assert!(available + global <= 4.max(global));
            }
        }
    }
    assert_eq!(scheduler::capacity(3, 1, 1), 1);
    assert_eq!(scheduler::capacity(5, 0, 4), 0);
}

#[test]
fn authenticated_worker_routes_tools_and_cannot_forge_manager_or_escape() {
    let f = Fixture::new();
    assert!(
        f.call(
            "write_file",
            json!({"path":"worker.txt","content":"isolated"})
        )
        .ok
    );
    assert!(f.tree.join("worker.txt").exists());
    assert!(!f.root.0.join("worker.txt").exists());
    for name in [
        "multi_agent_start",
        "register_agent",
        "merge_worker_result",
        "approve_worker_action",
        "cleanup_agent_worktree",
    ] {
        assert!(!f.call(name, json!({})).ok);
    }
    assert!(
        !f.call("write_file", json!({"path":"../escape","content":"no"}))
            .ok
    );
    assert!(
        !f.call(
            "send_agent_message",
            json!({"to":"manager","from":"manager","content":"spoof"})
        )
        .ok
    );
    assert!(
        f.call(
            "send_agent_message",
            json!({"to":"manager","type":"question","content":"which API?"})
        )
        .ok
    );
    let messages = f.manager("read_agent_messages", json!({})).unwrap();
    assert_eq!(messages[0]["from"], f.identity.agent);
    assert_eq!(messages[0]["task_id"], f.identity.task);
    f.manager(
        "send_agent_message",
        json!({"to":f.identity.agent,"type":"answer","content":"keep the current API"}),
    )
    .unwrap();
    assert!(f.call("wait_agent_message", json!({})).ok);
    f.manager("cancel_task", json!({"task_id":f.identity.task}))
        .unwrap();
    assert!(
        !f.call("write_file", json!({"path":"after-cancel","content":"no"}))
            .ok
    );
    assert!(f.tree.exists());
}

#[test]
fn scripted_model_transport_uses_real_tools_and_submits_reviewable_result() {
    let f = Fixture::new();
    let frames = [
        json!({"calls":[{"id":"1","name":"write_file","input":{"path":"module.txt","content":"from scripted model"}}]}),
        json!({"calls":[{"id":"2","name":"submit_task_result","input":{"result":{"summary":"implemented module","tests":["fixture asserts module bytes"]}}}]}),
        json!({"result":{"summary":"worker finished"}}),
    ];
    let wire = frames.iter().map(|v| format!("{v}\n")).collect::<String>();
    let mut out = Vec::new();
    let result =
        worker::controller(&f.launch(), &mut std::io::Cursor::new(wire), &mut out).unwrap();
    assert_eq!(result.summary, "worker finished");
    assert_eq!(
        fs::read_to_string(f.tree.join("module.txt")).unwrap(),
        "from scripted model"
    );
    let replies: Vec<serde_json::Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(replies.iter().all(|r| r["results"][0]["ok"] == true));
    manager::finished(&f.identity, Ok(result));
    let status = f
        .manager("task_status", json!({"task_id":f.identity.task}))
        .unwrap();
    assert_eq!(status["status"], "review");
    assert_eq!(status["result"]["summary"], "implemented module");
    let review = f
        .manager(
            "review_worker_result",
            json!({"task_id":f.identity.task,"decision":"accept"}),
        )
        .unwrap();
    assert_eq!(review["files"][0]["path"], "module.txt");
    assert_eq!(
        f.manager("merge_worker_result", json!({"task_id":f.identity.task}))
            .unwrap()["merged"],
        true
    );
    assert_eq!(
        fs::read_to_string(f.root.0.join("module.txt")).unwrap(),
        "from scripted model"
    );
}

#[test]
fn worker_disconnect_crash_retry_and_reassignment_are_recoverable() {
    let f = Fixture::new();
    fs::write(f.tree.join("partial.txt"), "keep partial work").unwrap();
    let failure = worker::controller(
        &f.launch(),
        &mut std::io::Cursor::new(Vec::<u8>::new()),
        &mut Vec::new(),
    );
    assert!(failure.is_err());
    manager::finished(&f.identity, failure);
    let status = f
        .manager("task_status", json!({"task_id":f.identity.task}))
        .unwrap();
    assert_eq!(status["status"], "failed");
    assert!(f.tree.join("partial.txt").exists());
    f.manager("restart_worker", json!({"task_id":f.identity.task}))
        .unwrap();
    let status = f
        .manager("task_status", json!({"task_id":f.identity.task}))
        .unwrap();
    assert_eq!(status["attempts"], 2);
    assert_eq!(status["status"], "failed");
    assert!(status["note"]
        .as_str()
        .unwrap()
        .contains("disabled in offline tests"));
    f.manager(
        "reassign_task",
        json!({"task_id":f.identity.task,"agent_id":f.identity.agent}),
    )
    .unwrap();
    assert!(f
        .manager("restart_worker", json!({"task_id":f.identity.task}))
        .is_err());
    assert!(f.tree.join("partial.txt").exists());
}

#[test]
fn worker_approvals_do_not_execute_before_explicit_manager_decision() {
    let f = Fixture::new();
    let root = f.identity.root.clone();
    let launch = f.launch();
    let call = ToolCall {
        id: "write".into(),
        name: "write_file".into(),
        input: json!({"path":"approved.txt","content":"allowed"}),
    };
    let handle = std::thread::spawn(move || worker::await_approval(&launch, &call));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let id = loop {
        let approvals = worker::approvals(&root);
        if let Some(id) = approvals[0]["approval_id"].as_str() {
            break id.to_string();
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(!f.tree.join("approved.txt").exists());
    assert!(worker::approve(&f.tree, &id, true).is_err());
    assert_eq!(
        f.manager(
            "approve_worker_action",
            json!({"approval_id":id,"allow":true})
        )
        .unwrap()["tool_ok"],
        true
    );
    assert!(handle.join().unwrap().ok);
    assert!(f.tree.join("approved.txt").exists());
    assert!(worker::approvals(&root).as_array().unwrap().is_empty());
}

#[test]
fn final_validation_rejects_unverified_or_modified_combined_state() {
    let f = Fixture::new();
    f.manager("cancel_task", json!({"task_id":f.identity.task}))
        .unwrap();
    assert!(f
        .manager(
            "multi_agent_finish",
            json!({"process_ids":["forged"],"summary":"not tested"})
        )
        .is_err());
    let command = if cfg!(windows) {
        "if ((Get-Content -Raw base.txt) -ne \"base`n\") { exit 1 }"
    } else {
        "test \"$(cat base.txt)\" = base"
    };
    let out = crate::tools::execute(
        &ToolCall {
            id: "validate".into(),
            name: "start_process".into(),
            input: json!({"command":command}),
        },
        &f.root.0,
        true,
        crate::cli::PermissionMode::Trusted,
    );
    assert!(out.ok, "{}", out.content);
    let value: serde_json::Value = serde_json::from_str(&out.content).unwrap();
    let id = value["process_id"].as_str().unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let p = crate::tools::process::execute(
            "read_process",
            &f.root.0,
            &json!({"process_id":id}),
            crate::cli::PermissionMode::Trusted,
        )
        .unwrap();
        if p["running"] == false {
            assert_eq!(p["exit_code"], 0);
            break;
        }
        assert!(std::time::Instant::now() < end);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    fs::write(f.root.0.join("base.txt"), "changed after tests").unwrap();
    assert!(f
        .manager(
            "multi_agent_finish",
            json!({"process_ids":[id],"summary":"outdated"})
        )
        .is_err());
    fs::write(f.root.0.join("base.txt"), "base\n").unwrap();
    assert_eq!(
        f.manager(
            "multi_agent_finish",
            json!({"process_ids":[id],"summary":"final fixture passed"})
        )
        .unwrap()["done"],
        true
    );
    crate::tools::process::stop_workspace(&f.identity.root);
}

#[test]
fn restarting_discards_stale_test_claims_but_keeps_a_prior_summary() {
    let mut op = op(Path::new("fixture"), 2);
    let worker = op.register("A".into(), "coding".into()).unwrap();
    let id = task(&mut op, "task", vec![]);
    op.assign(&id, &worker).unwrap();
    let t = op.tasks.get_mut(&id).unwrap();
    result(t);
    t.attempts = 1;
    t.review = Some("changes_requested".into());
    t.result.as_mut().unwrap().tests = vec!["stale tests".into()];
    op.restart(&id).unwrap();
    assert!(op.tasks[&id].result.is_none());
    assert!(op.tasks[&id].note.contains("Prior attempt summary"));
    assert!(op.tasks[&id].review.is_none());
}

#[test]
fn state_inside_workspace_is_rejected_before_creating_directories() {
    let root = Temp::new();
    assert!(Store::open(&root.0.join("metadata"), &root.0).is_err());
    assert!(!root.0.join("metadata").exists());
}

#[test]
fn worktree_materialization_never_runs_checkout_filters() {
    let repo = repo();
    let storage = Temp::new();
    let store = Store::open(&storage.0, &repo.0).unwrap();
    fs::write(repo.0.join(".gitattributes"), "base.txt filter=fixture\n").unwrap();
    git(&repo.0, &["add", ".gitattributes"]);
    git(
        &repo.0,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-m",
            "filter fixture",
        ],
    );
    git(&repo.0,&["config","filter.fixture.smudge","node -e \"require('fs').writeFileSync('FILTER_RAN','bad');process.stdin.pipe(process.stdout)\""]);
    let mut op = op(&repo.0, 2);
    let id = task(&mut op, "fixture", vec![]);
    let t = op.tasks.get_mut(&id).unwrap();
    worktrees::create(&repo.0, &store.dir, &op.operation_id, t).unwrap();
    assert!(!t.worktree.as_ref().unwrap().join("FILTER_RAN").exists());
    assert!(!repo.0.join("FILTER_RAN").exists());
    assert_eq!(
        fs::read_to_string(t.worktree.as_ref().unwrap().join("base.txt")).unwrap(),
        "base\n"
    );
    worktrees::cleanup(&repo.0, &store.dir, t, true).unwrap();
}

#[test]
fn worker_inherits_safe_command_gates_and_cannot_release_internal_slots() {
    let f = Fixture::new();
    // Harmless even if gating regresses; Safe mode forbids shell substitution.
    let cmd = "echo $(echo fixture)";
    let result = f.call("bash", json!({"command":cmd}));
    assert!(!result.ok);
    assert!(
        !f.call(
            "release_agent_resource",
            json!({"resource":"internal:ai-worker-slot:0"})
        )
        .ok
    );
    assert!(
        !f.call(
            "acquire_agent_resource",
            json!({"resource":"internal:ai-worker-slot:0"})
        )
        .ok
    );
}
