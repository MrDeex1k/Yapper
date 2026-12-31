use super::*;

fn poll(options: &[&[&str]]) -> Poll {
    Poll {
        closed_at: None,
        options: options
            .iter()
            .map(|voters| PollOption {
                text: "text".to_owned(),
                voters: voters
                    .iter()
                    .map(|name| Person {
                        id: format!("id-{name}"),
                        nickname: (*name).to_owned(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

#[test]
fn a_person_with_two_votes_counts_once() {
    let poll = poll(&[&["Ada", "Jan"], &["Ada"], &[]]);
    assert_eq!(
        Totals::of(&poll),
        Totals {
            votes: 3,
            people: 2
        }
    );
}

#[test]
fn a_click_withdraws_only_the_own_vote() {
    let mut poll = poll(&[&["Ada", "Jan"], &["Jan"]]);
    assert_eq!(next_vote(&poll, 0, "id-Ada"), Some(VoteChange::Withdraw));
    assert_eq!(next_vote(&poll, 1, "id-Ada"), Some(VoteChange::Cast));
    assert_eq!(next_vote(&poll, 2, "id-Ada"), None);
    poll.closed_at = Some("2026-12-30T12:00:00Z".to_owned());
    assert_eq!(next_vote(&poll, 0, "id-Ada"), None);
}

#[test]
fn a_double_click_casts_one_vote() {
    let start = Instant::now();
    let after = |milliseconds| start + Duration::from_millis(milliseconds);
    let key = |option| ("message".to_owned(), option);
    let mut votes = Votes::default();
    assert!(votes.begin(key(0), start));
    assert!(!votes.begin(key(0), after(600)), "the answer is missing");
    votes.finish(&key(0), VoteChange::Cast, Some(3));
    assert_eq!(votes.synced_change(&key(0), 1), Some(VoteChange::Cast));
    assert_eq!(votes.synced_change(&key(0), 2), Some(VoteChange::Cast));
    assert_eq!(votes.synced_change(&key(0), 3), None);
    votes.prune(&[]);
    assert!(votes.synced.is_empty());
    assert!(votes.begin(key(0), after(600)));
    // The answer of a fast server arrives between the two clicks.
    votes.finish(&key(0), VoteChange::Withdraw, Some(4));
    assert!(!votes.begin(key(0), after(700)));
    assert!(votes.begin(key(1), after(700)), "another option");
    // A failed vote can be retried at once.
    votes.finish(&key(1), VoteChange::Cast, None);
    assert!(votes.begin(key(1), after(800)));
    votes.finish(&key(1), VoteChange::Cast, Some(3));
    assert!(votes.begin(key(1), after(1400)));
}

#[test]
fn an_option_names_three_people() {
    let poll = poll(&[&["Ada", "Jan", "Ola", "Ewa", "Iga"]]);
    assert_eq!(
        names(&poll.options[0].voters, SHOWN_NAMES),
        "Ada, Jan, Ola, +2"
    );
}

#[test]
fn the_same_poll_repeats_its_request() {
    let contents = |option: &str| Contents {
        question: "Question?".to_owned(),
        options: vec!["a".to_owned(), option.to_owned()],
    };
    let mut retry = None;
    let first = request_id(&mut retry, &contents("b"));
    assert_eq!(request_id(&mut retry, &contents("b")), first);
    let changed = request_id(&mut retry, &contents("c"));
    assert_ne!(changed, first);
    assert_ne!(request_id(&mut retry, &contents("b")), first);
}
