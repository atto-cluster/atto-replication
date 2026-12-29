//! Apply a committed Raft prefix and restore the last checkpoint.
//! Fixed command format: three nonzero big-endian u64s, actor, owner, incarnation.
//! An empty Raft leader entry advances the index but does not issue a grant.
use atto_consensus::{Result, Voter};
use std::collections::BTreeMap;
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Directory {
    index: u64,
    grants: BTreeMap<u64, (u64, u64, u64)>,
}
impl Directory {
    pub fn index(&self) -> u64 {
        self.index
    }
    /// (owner, incarnation, ownership epoch). A replica's view can be stale.
    pub fn lookup(&self, actor: u64) -> Option<(u64, u64, u64)> {
        self.grants.get(&actor).copied()
    }
    pub fn catch_up(&mut self, voter: &Voter) -> Result<()> {
        loop {
            let page = voter.committed(self.index)?;
            if page.is_empty() {
                return Ok(());
            }
            for (idx, b) in page {
                if self.index.checked_add(1) != Some(idx) {
                    return Err("non-contiguous log".into());
                }
                if !b.is_empty() {
                    let [actor, owner, inc] = fields(&b)?;
                    self.grants.insert(actor, (owner, inc, idx));
                }
                self.index = idx;
            }
        }
    }
    pub fn snapshot(&self) -> Vec<u8> {
        let mut out = b"DIR1".to_vec();
        out.extend(self.index.to_be_bytes());
        out.extend((self.grants.len() as u64).to_be_bytes());
        for (&a, &(n, i, e)) in &self.grants {
            for v in [a, n, i, e] {
                out.extend(v.to_be_bytes())
            }
        }
        out
    }
    /// Only for a trusted checkpoint. Caller must validate its origin and group.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() < 20 || &bytes[..4] != b"DIR1" || (bytes.len() - 20) % 32 != 0 {
            return Err("invalid snapshot".into());
        }
        let index = u64::from_be_bytes(bytes[4..12].try_into()?);
        if u64::from_be_bytes(bytes[12..20].try_into()?) != ((bytes.len() - 20) / 32) as u64 {
            return Err("wrong grant count".into());
        }
        if index <= self.index {
            return Err("stale checkpoint".into());
        }
        let mut grants = BTreeMap::new();
        let mut prev = 0;
        let mut epochs = std::collections::BTreeSet::new();
        for r in bytes[20..].chunks_exact(32) {
            let [a, n, i] = fields(&r[..24])?;
            let e = u64::from_be_bytes(r[24..].try_into()?);
            if a <= prev || e == 0 || e > index || !epochs.insert(e) {
                return Err("noncanonical grant".into());
            }
            grants.insert(a, (n, i, e));
            prev = a;
        }
        self.index = index;
        self.grants = grants;
        Ok(())
    }
}
fn fields(bytes: &[u8]) -> Result<[u64; 3]> {
    if bytes.len() != 24 {
        return Err("bad command length".into());
    }
    let mut values = [0; 3];
    for (slot, v) in values.iter_mut().zip(bytes.chunks_exact(8)) {
        *slot = u64::from_be_bytes(v.try_into()?)
    }
    if values.contains(&0) {
        return Err("zero field".into());
    }
    Ok(values)
}
pub fn grant(voter: &mut Voter, actor: u64, owner: u64, inc: u64) -> Result<()> {
    let b: Vec<_> = [actor, owner, inc]
        .into_iter()
        .flat_map(u64::to_be_bytes)
        .collect();
    fields(&b)?;
    voter.propose(b)
}
#[test]
fn catch_up_after_checkpoint() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut voters = (1..=5)
        .map(|n| Voter::open(n, &dir.path().join(n.to_string())))
        .collect::<Result<Vec<_>>>()?;
    let pump = |nodes: &mut Vec<Voter>| -> Result<()> {
        for _ in 0..64 {
            let mut msgs = vec![];
            for v in nodes.iter_mut() {
                msgs.extend(v.flush()?);
            }
            if msgs.is_empty() {
                return Ok(());
            }
            for m in msgs {
                nodes[m.to as usize - 1].step(m.from, m)?;
            }
        }
        Err("did not quiesce".into())
    };
    voters[0].campaign()?;
    pump(&mut voters)?;
    grant(&mut voters[0], 3, 7, 1)?;
    pump(&mut voters)?;
    let mut view = Directory::default();
    view.catch_up(&voters[0])?;
    let snap = view.snapshot();
    let mut replica = Directory::default();
    assert!(replica.restore(&snap[..snap.len() - 1]).is_err());
    assert!(replica.restore(&snap[..20]).is_err());
    replica.restore(&snap)?;
    assert_eq!(view, replica);
    grant(&mut voters[0], 3, 8, 2)?;
    pump(&mut voters)?;
    replica.catch_up(&voters[4])?;
    assert_eq!(replica.lookup(3).unwrap().0, 8);
    assert!(replica.restore(&snap).is_err());
    assert!(replica.index() > view.index());
    Ok(())
}
