use ide_core::CancellationToken;
use ide_docker::*;
use std::{path::Path, sync::Mutex, time::Duration};

#[test]
fn compose_resources_lifecycle_logs_and_stats() {
    let root = std::env::var("OSIRIS_QA_ROOT").unwrap();
    let ep = DockerEndpoint::default();
    let run = |args: &[&str]| {
        cli(&ep, Some(Path::new(&root)), &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), Duration::from_secs(180), None).unwrap()
    };
    let config = compose_config(&ep, Path::new(&root), &[]).unwrap();
    assert!(config.contains("18767"), "{config}");
    run(&["compose", "-p", "osirisliveqa", "up", "-d", "--build"]);
    let s = snapshot(&ep);
    assert!(s.errors.is_empty(), "{:?}", s.errors);
    let c = s.containers.iter().find(|c| c.compose_project.as_deref() == Some("osirisliveqa")).unwrap();
    assert_eq!(c.state, "running");
    assert_eq!(c.compose_service.as_deref(), Some("web"));
    assert!(c.ports.contains("18767"));
    assert!(!s.images.is_empty());
    assert!(s.networks.len() >= 2);
    assert!(!s.volumes.is_empty());
    let id = c.id.clone();
    assert!(inspect(&ep, DockerObject::Container, &id).unwrap().contains("8080"));
    assert!(!image_history(&ep, &c.image).unwrap().is_empty());
    assert!(!container_top(&ep, &id).unwrap().processes.is_empty());
    container_stats(&ep, &id).unwrap();
    container_resource_inspect(&ep, &id).unwrap();
    host_resources(&ep).unwrap();
    assert!(run(&["exec", &id, "wget", "-qO-", "http://127.0.0.1:8080"]).contains("osiris-docker-http"));
    let token = CancellationToken::new();
    let lines = Mutex::new(Vec::new());
    logs(&ep, &id, 20, false, true, &token, &|batch| lines.lock().unwrap().extend(batch)).unwrap();
    assert!(lines.into_inner().unwrap().iter().any(|line| line.text.contains("osiris-docker-ready")));
    for (op, state) in [(ContainerOp::Pause, "paused"), (ContainerOp::Unpause, "running"), (ContainerOp::Restart, "running"), (ContainerOp::Stop, "exited"), (ContainerOp::Start, "running")] {
        container_op(&ep, std::slice::from_ref(&id), op).unwrap();
        assert_eq!(snapshot(&ep).containers.iter().find(|c| c.id == id).unwrap().state, state);
    }
    for op in [ComposeOp::Stop, ComposeOp::Start, ComposeOp::Restart, ComposeOp::Down] {
        compose_op(&ep, "osirisliveqa", &c.compose_files, Some(&root), op, &token, &|_| {}).unwrap();
    }
    assert!(!snapshot(&ep).containers.iter().any(|c| c.id == id));
}

#[test]
fn engine_socket_without_cli() {
    assert!(docker_executable().is_none());
    let ep = DockerEndpoint::Socket { path: std::env::var("DOCKER_HOST").unwrap() };
    let snapshot_before = snapshot(&ep);
    assert!(snapshot_before.errors.is_empty(), "{:?}", snapshot_before.errors);
    let c = snapshot_before.containers.iter().find(|c| c.name == "osirisui-web-1").unwrap();
    assert_eq!(c.compose_project.as_deref(), Some("osirisui"));
    let ids = [c.id.clone()];
    container_op(&ep, &ids, ContainerOp::Start).unwrap();
    container_op(&ep, &ids, ContainerOp::Start).unwrap();
    let token = CancellationToken::new();
    let log = Mutex::new(Vec::new());
    logs(&ep, &c.id, 8, false, false, &token, &|batch| log.lock().unwrap().extend(batch)).unwrap();
    assert!(log.into_inner().unwrap().iter().any(|line| line.text.contains("osiris-docker-ready")));
    let count = std::cell::Cell::new(0);
    let result = stream_container_stats(&ep, &c.id, &token, &|_| {
        count.set(count.get() + 1);
        token.cancel();
    });
    assert_eq!(result.unwrap_err().kind, ide_core::error::ErrorKind::Cancelled);
    assert_eq!(count.get(), 1);
    assert!(inspect(&ep, DockerObject::Container, &c.id).unwrap().contains("8080"));
}
