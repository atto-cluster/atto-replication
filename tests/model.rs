//! Contract model for replication: fenced leader/follower writes, log
//! recovery after partition, and CRDT merges that commute.
//!
//! Models the design constraints in README.md: partitioned leader/follower
//! replication and explicit multi-writer CRDT semantics where appropriate.
//! Strongly consistent ownership (the leader term fences stale writers);
//! eventually consistent metadata (the CRDT). Test partitions, convergence,
//! fencing and recovery.
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
enum Write {
    Accepted,
    Fenced(u64), // stale term
    NotLeader(u64),
}

/// Leader/follower ownership: one writer per term. A proposal from a stale
/// term is fenced; a newer term takes over; the current term accepts only
/// from the leader.
#[derive(Default)]
struct Ownership {
    term: u64,
    leader: Option<u64>,
}

impl Ownership {
    fn propose(&mut self, from: u64, term: u64) -> Write {
        if term < self.term {
            return Write::Fenced(self.term);
        }
        if term > self.term {
            // New term: the proposer takes over.
            self.term = term;
            self.leader = Some(from);
            return Write::Accepted;
        }
        match self.leader {
            Some(l) if l == from => Write::Accepted,
            Some(l) => Write::NotLeader(l),
            None => {
                self.leader = Some(from);
                Write::Accepted
            }
        }
    }
}

/// The replicated journal: entries appended under the owning term, applied
/// by followers in order. A follower applies only a contiguous prefix — a
/// gap means it waits, never skips.
struct Journal {
    entries: Vec<(u64, u64)>, // (term, seq)
}

impl Journal {
    fn append(&mut self, term: u64) -> u64 {
        let seq = self.entries.len() as u64;
        self.entries.push((term, seq));
        seq
    }
    /// Apply up to `limit` (a follower's view of the log end). Returns the
    /// number of entries actually applied: contiguous from the start.
    fn apply_upto(&self, follower_upto: u64) -> u64 {
        follower_upto.min(self.entries.len() as u64)
    }
}

/// Add-wins G-Counter CRDT: each replica owns one counter; the merge is
/// the per-key maximum. Commutative, associative and idempotent by
/// construction — merge order never matters.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Crdt(BTreeMap<u64, u64>);

impl Crdt {
    fn increment(&mut self, replica: u64, by: u64) {
        *self.0.entry(replica).or_insert(0) += by;
    }
    fn merge(&self, other: &Crdt) -> Crdt {
        let mut out = self.clone();
        for (k, v) in &other.0 {
            let e = out.0.entry(*k).or_insert(0);
            *e = (*e).max(*v);
        }
        out
    }
    fn total(&self) -> u64 {
        self.0.values().sum()
    }
}

#[test]
fn stale_terms_are_fenced_and_new_terms_take_over() {
    let mut o = Ownership::default();
    assert_eq!(o.propose(1, 5), Write::Accepted); // node 1, term 5
    assert_eq!(o.propose(1, 5), Write::Accepted); // same leader, same term
    assert_eq!(o.propose(2, 5), Write::NotLeader(1)); // follower cannot write
    assert_eq!(o.propose(1, 4), Write::Fenced(5)); // stale term fenced
    assert_eq!(o.propose(2, 6), Write::Accepted); // new term: takeover
    assert_eq!(o.propose(1, 6), Write::NotLeader(2)); // old leader now fenced by role
    assert_eq!(o.propose(2, 4), Write::Fenced(6)); // its old term is stale too
}

#[test]
fn followers_apply_contiguous_prefixes_and_catch_up_after_partition() {
    let mut j = Journal { entries: Vec::new() };
    for _ in 0..5 {
        j.append(1);
    }
    // A follower that saw 3 entries applies exactly 3.
    assert_eq!(j.apply_upto(3), 3);
    // A follower ahead of the log applies what exists — never more.
    assert_eq!(j.apply_upto(99), 5);
    // After a partition the leader keeps appending; the lagging follower
    // converges by applying the new contiguous prefix.
    for _ in 0..3 {
        j.append(2);
    }
    assert_eq!(j.apply_upto(3), 3); // still lagging
    assert_eq!(j.apply_upto(8), 8); // caught up
}

#[test]
fn crdt_merges_commute_and_are_idempotent() {
    let mut a = Crdt::default();
    let mut b = Crdt::default();
    a.increment(1, 3);
    a.increment(2, 1);
    b.increment(2, 4);
    b.increment(3, 2);

    // Commutativity: merge(a, b) == merge(b, a).
    let ab = a.merge(&b);
    let ba = b.merge(&a);
    assert_eq!(ab, ba);
    // Per-key maximum semantics.
    assert_eq!(ab.0[&2], 4);
    assert_eq!(ab.total(), 3 + 4 + 2);

    // Idempotence: merging twice changes nothing.
    assert_eq!(ab.merge(&b), ab);
    // Convergence with more replicas in any order.
    let mut c = Crdt::default();
    c.increment(1, 10);
    let orders = vec![
        a.merge(&b).merge(&c),
        c.merge(&a).merge(&b),
        b.merge(&c).merge(&a),
    ];
    for o in &orders[1..] {
        assert_eq!(*o, orders[0]);
    }
}