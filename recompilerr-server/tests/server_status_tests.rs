//! The `server_status` events of the queue and of the running jobs, and their order (#177).

#[allow(dead_code)]
mod fakes;

use recompilerr_server::data::model::app_settings::AppSettings;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::repo::settings_repository::SettingsRepository;
use tokio::sync::broadcast::Receiver;

use fakes::space_lab::{SpaceLab, GB};

/// What the tests read of each event.
#[derive(Debug, PartialEq)]
enum Seen {
    /// Builds in the queue and running ones
    Status(usize, usize),
    /// The job of the game is shown as started
    Started(String),
}

use Seen::{Started, Status};

fn statuses(events: &mut Receiver<SseEvent>) -> Vec<Seen> {
    let mut statuses = seen(events);
    statuses.retain(|event| matches!(event, Status(..)));
    statuses
}

/// The events since the last call. A game is only listed when it is shown as started.
fn seen(events: &mut Receiver<SseEvent>) -> Vec<Seen> {
    let mut seen: Vec<Seen> = Vec::new();
    while let Ok(event) = events.try_recv() {
        match event {
            SseEvent::ServerStatus(status) => {
                seen.push(Status(status.queue_count, status.active_jobs))
            }
            SseEvent::GameUpdated(game) if game.status == GameStatus::Recompiling => {
                let started = Started(game.id);
                if !seen.contains(&started) {
                    seen.push(started);
                }
            }
            _ => {}
        }
    }
    seen
}

/// A server with one build at a time, and its events once the worker is running.
async fn lab(disk: u64, games: &[&str]) -> (SpaceLab, Receiver<SseEvent>) {
    lab_with_concurrency(1, disk, games).await
}

async fn lab_with_concurrency(
    concurrency: u32,
    disk: u64,
    games: &[&str],
) -> (SpaceLab, Receiver<SseEvent>) {
    let lab = SpaceLab::new(disk).await;
    let settings = AppSettings { concurrency, ..Default::default() };
    lab.settings.save_settings(&settings).await.unwrap();
    for id in games {
        lab.add_game(id).await;
    }
    let mut events = lab.state.sse_tx.subscribe();
    lab.state.scheduler.start_background_loops();
    // The startup sends one, with the size of the caches
    loop {
        if let SseEvent::ServerStatus(_) = events.recv().await.unwrap() {
            break;
        }
    }
    (lab, events)
}

async fn end_one_build(lab: &SpaceLab, game_id: &str) {
    lab.runner.permits.add_permits(1);
    lab.wait_for_status(game_id, GameStatus::Ready).await;
}

#[tokio::test]
async fn each_change_of_the_queue_is_sent_once_and_before_the_job_goes_on() {
    let (lab, mut events) = lab(1000 * GB, &["a", "b"]).await;

    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    assert_eq!(seen(&mut events), [Status(1, 0), Status(0, 1), Started("a".into())]);

    lab.enqueue("b").await;
    assert_eq!(seen(&mut events), [Status(1, 1)]);

    end_one_build(&lab, "a").await;
    lab.wait_until_started(2).await;
    let after_a: Vec<Seen> = seen(&mut events)
        .into_iter()
        .filter(|event| *event != Started("a".into()))
        .collect();
    assert_eq!(after_a, [Status(1, 0), Status(0, 1), Started("b".into())]);

    end_one_build(&lab, "b").await;
    lab.wait_until_idle().await;
    assert_eq!(statuses(&mut events), [Status(0, 0)]);
}

#[tokio::test]
async fn a_job_that_fails_before_its_build_is_sent_as_running_and_as_ended() {
    // It can never fit on this disk
    let (lab, mut events) = lab(2 * GB, &["a"]).await;

    lab.enqueue("a").await;
    lab.wait_for_status("a", GameStatus::Failed).await;
    lab.wait_until_idle().await;

    assert_eq!(seen(&mut events), [Status(1, 0), Status(0, 1), Status(0, 0)]);
    assert!(lab.started().is_empty());
}

#[tokio::test]
async fn a_job_that_waits_for_disk_space_stays_in_the_queue() {
    // Two builds can run at once, but the disk only has room for one
    let (lab, mut events) = lab_with_concurrency(2, 20 * GB, &["a", "b"]).await;
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    seen(&mut events);

    lab.enqueue("b").await;
    lab.wait_until_waiting("b").await;
    assert_eq!(statuses(&mut events), [Status(1, 1)]);

    end_one_build(&lab, "a").await;
    lab.wait_until_started(2).await;
    assert_eq!(statuses(&mut events), [Status(1, 0), Status(0, 1)]);
    end_one_build(&lab, "b").await;
}

#[tokio::test]
async fn a_cancelled_job_of_the_queue_is_sent_once() {
    let (lab, mut events) = lab(1000 * GB, &["a", "b"]).await;
    lab.enqueue("a").await;
    lab.wait_until_started(1).await;
    lab.enqueue("b").await;
    seen(&mut events);

    lab.state.scheduler.cancel_build("b").await.unwrap();

    assert_eq!(seen(&mut events), [Status(0, 1)]);
}

#[tokio::test]
async fn a_cancelled_running_job_is_sent_when_it_ends() {
    for with_waiting in [false, true] {
        let (lab, mut events) = lab(1000 * GB, &["a"]).await;
        lab.enqueue("a").await;
        lab.wait_until_started(1).await;
        seen(&mut events);
        if with_waiting {
            // Another build of the same game, and the same request again, which changes nothing
            lab.enqueue("a").await;
            lab.enqueue("a").await;
            assert_eq!(statuses(&mut events), [Status(1, 1)]);
        }

        lab.state.scheduler.cancel_build("a").await.unwrap();
        lab.wait_until_idle().await;

        let expected: &[Seen] = if with_waiting {
            &[Status(0, 1), Status(0, 0)]
        } else {
            &[Status(0, 0)]
        };
        assert_eq!(statuses(&mut events), expected);
    }
}

#[tokio::test]
async fn a_burst_of_changes_shares_the_next_status() {
    let lab = SpaceLab::new(1000 * GB).await;
    let mut events = lab.state.sse_tx.subscribe();
    let read = lab.settings.stall_next_read();
    let scheduler = &lab.state.scheduler;
    let burst = futures::future::join_all((0..10).map(|_| scheduler.broadcast_server_status()));
    let release = async {
        read.started.acquire().await.unwrap().forget();
        // The other nine are waiting by now
        tokio::task::yield_now().await;
        read.release.add_permits(1);
    };

    tokio::join!(burst, release);

    // The one that was being read, and one for all that came meanwhile
    assert_eq!(seen(&mut events), [Status(0, 0), Status(0, 0)]);
}
