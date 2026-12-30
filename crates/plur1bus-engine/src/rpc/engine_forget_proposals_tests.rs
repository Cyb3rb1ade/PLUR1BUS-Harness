//! A proposal of the daily job is made of its cards, so it goes with any of them: real captures, a real daily
//! job and a real `engine.memory.forget`.
use super::*;
use crate::{
    ops::tombstone_refs::MissingRefs,
    rpc::diagnostics::reported,
    store::{directory::TrustedDirectory, kernel_lease},
};

/// What was proposed for the one person there is.
struct Proposed {
    world: World,
    file: PathBuf,
    /// The card [`World::forget`] takes, the dream that goes with it, and a card that has nothing to do with
    /// them. Each of them has a twin with the same words.
    cards: [MemoryRow; 3],
}

impl Proposed {
    fn new(marker: Marker) -> Self {
        let world = world(marker, false);
        let mut config = serde_json::to_value(world.host.config()).unwrap();
        config["dailyConsolidation"] = json!({"enabled":true});
        world
            .host
            .set_config(serde_json::from_value(config).unwrap());
        let dream = world.dream(JobName::LightDream);
        let root = world.root();
        let forgotten = card(root, "owner-a", |row| {
            row.text.contains("number 12") && !row.text.contains(marker)
        });
        let other = card(root, "owner-a", |row| row.text.contains("gelb"));
        let mut twins = Vec::new();
        for (id, card) in [(41, &forgotten), (42, &dream), (43, &other)] {
            let mut twin = other.clone();
            twin.id = uuid::Uuid::from_u128(id).to_string();
            twin.text.clone_from(&card.text);
            twins.push(twin);
        }
        world.table().upsert(&twins).unwrap();
        let run = world.run(JobName::ConsolidateDaily);
        assert_eq!(run.outcome, JobOutcome::Completed, "{run:?}");
        let persons = fs::read_dir(root.join("db/_consolidation")).unwrap();
        let mut persons: Vec<_> = persons.map(|person| person.unwrap().path()).collect();
        assert_eq!(persons.len(), 1);
        let file = persons.remove(0);
        let proposed = Self {
            file: file.join(".adaptive-learning/merge-proposals.jsonl"),
            cards: [forgotten, dream, other],
            world,
        };
        assert_eq!(proposed.named(), [true; 3]);
        proposed
    }

    /// Which of the cards a proposal still names.
    fn named(&self) -> [bool; 3] {
        let text = fs::read_to_string(&self.file).unwrap();
        [0, 1, 2].map(|card| text.contains(&self.cards[card].id))
    }

    /// The recovery pass, and what it reports.
    fn pass(&self) -> Vec<(&'static str, &'static str)> {
        let base = self.world.root().join("db");
        let stores = self.world.engine.live_stores.recall_pools().unwrap();
        let missing = MissingRefs::new(base.clone(), base.join("_neo"), stores);
        reported::take();
        missing
            .with_diaries(self.world.host.clone())
            .run(&Cancel::never());
        reported::take()
    }
}

/// The card, and the dream that told of its message. A backup brings the file back while the deletion stands.
#[test]
fn a_proposal_goes_with_any_of_its_cards() {
    let proposed = Proposed::new("Schwarzdornspeicher");
    let before = fs::read(&proposed.file).unwrap();
    proposed.world.forget();
    assert_eq!(proposed.named(), [false, false, true]);
    let after = fs::read(&proposed.file).unwrap();
    for _ in 0..2 {
        fs::write(&proposed.file, &before).unwrap();
        assert_eq!(proposed.pass(), []);
        assert_eq!(fs::read(&proposed.file).unwrap(), after);
    }
    // Nobody decided on the rest in time, and the daily job does not run any more.
    proposed.world.later(DAY);
    assert_eq!(proposed.pass(), []);
    assert_eq!(proposed.named(), [false; 3]);
    assert!(fs::read_to_string(&proposed.file)
        .unwrap()
        .contains("fingerprints"));
    proposed.world.engine.close(None).unwrap();
}

/// The daily job works with the file for as long as a model answers. The deletion does not wait for it, and
/// the recovery pass does what is left.
#[test]
fn what_forget_cannot_take_out_at_once_goes_later() {
    let proposed = Proposed::new("Traubenkirschspeicher");
    let before = fs::read(&proposed.file).unwrap();
    let dir = TrustedDirectory::open(proposed.file.parent().unwrap()).unwrap();
    let job = kernel_lease::acquire(&dir, "consolidation", &Cancel::never(), &mut || {}).unwrap();
    proposed.world.forget();
    assert_eq!(fs::read(&proposed.file).unwrap(), before);
    drop(job);
    assert_eq!(proposed.pass(), []);
    assert_eq!(proposed.named(), [false, false, true]);
    proposed.world.engine.close(None).unwrap();
}
