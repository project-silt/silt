//! Silt consensus primitives: Silt slots (block production) and Silt finality.
//!
//! Silt slots keeps the shape of Aura (fixed slots, one leader per slot, one seal per
//! block; `sc-consensus-aura`, Parity Technologies) with a seeded leader draw from an open
//! set of bonded seats. Silt finality follows GRANDPA (Stewart and Kokoris-Kogia; the
//! `finality-grandpa` crate and `sc-consensus-grandpa`, Parity Technologies) with a committee
//! drawn from the seats. Every consensus signature is ML-DSA-65 (FIPS 204), signed
//! deterministically (all-zero randomness), as in Silt's own `substrate/consensus` signer.
//!
//! This crate holds what both the runtime and the node need: key and seat types, digests,
//! engine ids, signing payloads and contexts, the finality certificate and its checker,
//! equivocation proofs, the runtime API and the inherent identifier.

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use alloc::vec::Vec;
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use scale_info::TypeInfo;
use sp_core::{ConstU32, H256, bounded::BoundedVec};
use sp_runtime::{ConsensusEngineId, traits::Header as HeaderT, DigestItem};

pub use subtensor_hashed::mldsa::{PUBLIC_KEY_LEN, SIGNATURE_LEN};

#[cfg(test)]
mod tests;

/// Silt v2 seat-key declarations, signed before the old chain halts.
pub mod v2_declaration;
pub mod dev_keys;

/// A seat: one permanently bonded consensus position. Ids are never reused.
pub type SeatId = u32;
/// Generation of a seat's consensus key (bumped by each rotation).
pub type KeyGen = u16;
/// Committee set id.
pub type SetId = u64;
/// Finality round number within a set.
pub type RoundNumber = u64;
/// Block numbers are `u32` on Silt.
pub type BlockNumber = u32;

/// Scheme byte of an ML-DSA-65 key. The only scheme accepted today; others (for example
/// FN-DSA/Falcon-512 once final) can be added by runtime upgrade without a storage change.
pub const SCHEME_MLDSA65: u8 = 0;

/// Engine id of Silt slots (pre-runtime digest and seal).
pub const SILT_ENGINE_ID: ConsensusEngineId = *b"SILT";
/// Engine id of Silt finality (consensus logs and justifications).
pub const SILT_FINALITY_ENGINE_ID: ConsensusEngineId = *b"SFNL";
/// Inherent carrying a finality certificate (`note_finality`).
pub const INHERENT_IDENTIFIER: sp_inherents::InherentIdentifier = *b"sltfinal";

/// ML-DSA signing contexts (domain separation; each message type has its own).
pub mod context {
    pub const SEAL: &[u8] = b"silt/seal/v1";
    pub const FINALITY_VOTE: &[u8] = b"silt/finality-vote/v1";
    pub const CHECK_IN: &[u8] = b"silt/check-in/v1";
    pub const SEAT_POP: &[u8] = b"silt/seat-pop/v1";
    pub const EMERGENCY_REDRAW: &[u8] = b"silt/emergency-redraw/v1";
}

/// Hash-input domains for the deterministic draws.
pub mod domain {
    pub const LEADER_SEED: &[u8] = b"silt/leader-seed/v1";
    pub const LEADER_SEED_SKIP: &[u8] = b"silt/leader-seed-skip/v1";
    pub const LEADER: &[u8] = b"silt/leader/v1";
    pub const COMMITTEE: &[u8] = b"silt/committee/v1";
    pub const EMERGENCY_COMMITTEE: &[u8] = b"silt/emergency-committee/v1";
}

/// An ML-DSA-65 signature (3,309 bytes).
///
/// Encoded as the raw 3,309 bytes. Its metadata type describes those bytes as two fixed
/// arrays (`head: [u8; 2048]`, `tail: [u8; 1261]`, the same encoding), because some clients
/// reject fixed arrays longer than 2,048 entries.
#[derive(Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen)]
pub struct Signature(pub [u8; SIGNATURE_LEN]);

/// Length of the first metadata array of a [`Signature`].
pub const SIGNATURE_HEAD_LEN: usize = 2_048;

impl TypeInfo for Signature {
    type Identity = Self;

    fn type_info() -> scale_info::Type {
        scale_info::Type::builder()
            .path(scale_info::Path::new("Signature", module_path!()))
            .composite(
                scale_info::build::Fields::named()
                    .field(|f| f.ty::<[u8; SIGNATURE_HEAD_LEN]>().name("head").type_name("[u8; 2048]"))
                    .field(|f| {
                        f.ty::<[u8; SIGNATURE_LEN - SIGNATURE_HEAD_LEN]>()
                            .name("tail")
                            .type_name("[u8; 1261]")
                    }),
            )
    }
}

impl core::fmt::Debug for Signature {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let head = self.0.get(..8).unwrap_or_default();
        write!(f, "Signature(0x")?;
        for b in head {
            write!(f, "{b:02x}")?;
        }
        write!(f, "..)")
    }
}

impl Signature {
    pub fn from_slice(bytes: &[u8]) -> Option<Self> {
        <[u8; SIGNATURE_LEN]>::try_from(bytes).ok().map(Self)
    }
}

/// A consensus public key with its scheme byte.
#[derive(
    Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen, Debug,
)]
pub struct ConsensusKey {
    pub scheme: u8,
    pub public: BoundedVec<u8, ConstU32<{ PUBLIC_KEY_LEN as u32 }>>,
}

/// `blake2_256(scheme ‖ public)`.
pub type KeyHash = H256;

impl ConsensusKey {
    /// An ML-DSA-65 key from its 1,952 public-key bytes.
    pub fn mldsa65(public: &[u8; PUBLIC_KEY_LEN]) -> Self {
        Self {
            scheme: SCHEME_MLDSA65,
            public: BoundedVec::truncate_from(public.to_vec()),
        }
    }

    /// From raw bytes; `None` if the length is not 1,952.
    pub fn mldsa65_from_slice(public: &[u8]) -> Option<Self> {
        let arr = <[u8; PUBLIC_KEY_LEN]>::try_from(public).ok()?;
        Some(Self::mldsa65(&arr))
    }

    pub fn key_hash(&self) -> KeyHash {
        let mut buf = Vec::with_capacity(self.public.len().saturating_add(1));
        buf.push(self.scheme);
        buf.extend_from_slice(&self.public);
        H256(sp_core::hashing::blake2_256(&buf))
    }

    /// Scheme 0 with exactly 1,952 bytes.
    pub fn is_well_formed(&self) -> bool {
        self.scheme == SCHEME_MLDSA65 && self.public.len() == PUBLIC_KEY_LEN
    }

    /// Verify `sig` over `message` in `ctx`. False for malformed keys.
    pub fn verify(&self, ctx: &[u8], message: &[u8], sig: &Signature) -> bool {
        if !self.is_well_formed() {
            return false;
        }
        let Ok(pk) = <[u8; PUBLIC_KEY_LEN]>::try_from(self.public.as_slice()) else {
            return false;
        };
        subtensor_hashed::mldsa::verify_message(&pk, message, ctx, &sig.0)
    }
}

/// A signer holding a 32-byte ML-DSA-65 seed (FIPS 204 `ξ`). Signing is deterministic: the
/// optional randomness is all zero (as in Silt's `substrate/consensus/src/signing.rs`), so a
/// repeated message gives identical bytes and never looks like an equivocation.
#[cfg(feature = "std")]
pub struct Signer {
    seed: [u8; 32],
    public: [u8; PUBLIC_KEY_LEN],
}

#[cfg(feature = "std")]
impl Signer {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        let public = subtensor_hashed::mldsa::public_key_from_seed(&seed)
            .unwrap_or([0u8; PUBLIC_KEY_LEN]);
        Self { seed, public }
    }
    pub fn public(&self) -> ConsensusKey {
        ConsensusKey::mldsa65(&self.public)
    }
    pub fn key_hash(&self) -> KeyHash {
        self.public().key_hash()
    }
    pub fn sign(&self, ctx: &[u8], message: &[u8]) -> Signature {
        let sig = subtensor_hashed::mldsa::sign_message(&self.seed, message, ctx, &[0u8; 32])
            .unwrap_or([0u8; SIGNATURE_LEN]);
        Signature(sig)
    }
}

/// Dev and test seat seeds: `blake2_256("silt-dev-seat/v1" ‖ name)`, e.g. `//One`,
/// `//Node3-Seat2`, `//Emergency`. Never use these on a real chain.
pub fn dev_seed(name: &str) -> [u8; 32] {
    let mut buf = b"silt-dev-seat/v1".to_vec();
    buf.extend_from_slice(name.as_bytes());
    sp_core::hashing::blake2_256(&buf)
}

/// Pre-runtime digest of Silt slots (14 bytes SCALE).
#[derive(Clone, Copy, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Debug)]
pub struct SiltPreDigest {
    pub slot: u64,
    pub seat: SeatId,
    pub key_gen: KeyGen,
}

impl SiltPreDigest {
    pub fn to_digest_item(&self) -> DigestItem {
        DigestItem::PreRuntime(SILT_ENGINE_ID, self.encode())
    }
}

/// Find the Silt pre-digest among a header's digest items.
pub fn find_pre_digest<'a>(logs: impl IntoIterator<Item = &'a DigestItem>) -> Option<SiltPreDigest> {
    logs.into_iter().find_map(|item| match item {
        DigestItem::PreRuntime(id, data) if *id == SILT_ENGINE_ID => {
            SiltPreDigest::decode(&mut &data[..]).ok()
        }
        _ => None,
    })
}

/// The seal digest item for a signature.
pub fn seal_item(sig: &Signature) -> DigestItem {
    DigestItem::Seal(SILT_ENGINE_ID, sig.0.to_vec())
}

/// Seal payload: `SCALE(GenesisHash, pre_seal_hash)`.
pub fn seal_payload(genesis: &H256, pre_seal_hash: &H256) -> Vec<u8> {
    (genesis, pre_seal_hash).encode()
}

/// Split a sealed header into (header without seal, seal signature). The seal must be the
/// last digest item.
pub fn take_seal<H: HeaderT>(mut header: H) -> Option<(H, Signature)> {
    let item = header.digest_mut().pop()?;
    match item {
        DigestItem::Seal(id, data) if id == SILT_ENGINE_ID => {
            Some((header, Signature::from_slice(&data)?))
        }
        _ => None,
    }
}

/// Check a sealed header's seal with `key`. Returns the pre-digest on success.
pub fn check_header_seal<H: HeaderT<Hash = H256>>(
    header: &H,
    genesis: &H256,
    key: &ConsensusKey,
) -> Option<SiltPreDigest> {
    let (pre, sig) = take_seal(header.clone())?;
    let digest = find_pre_digest(pre.digest().logs())?;
    let pre_hash = pre.hash();
    key.verify(context::SEAL, &seal_payload(genesis, &pre_hash), &sig)
        .then_some(digest)
}

/// A finality vote message; SCALE-identical to `finality_grandpa::Message<H256, u32>`
/// (variants 0, 1, 2, each `(target_hash, target_number)`).
#[derive(Clone, Copy, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Debug)]
pub enum VoteMessage {
    #[codec(index = 0)]
    Prevote(H256, BlockNumber),
    #[codec(index = 1)]
    Precommit(H256, BlockNumber),
    #[codec(index = 2)]
    PrimaryPropose(H256, BlockNumber),
}

impl VoteMessage {
    pub fn target(&self) -> (H256, BlockNumber) {
        match *self {
            Self::Prevote(h, n) | Self::Precommit(h, n) | Self::PrimaryPropose(h, n) => (h, n),
        }
    }
    /// 0 = prevote, 1 = precommit, 2 = primary propose.
    pub fn phase(&self) -> u8 {
        match self {
            Self::Prevote(..) => 0,
            Self::Precommit(..) => 1,
            Self::PrimaryPropose(..) => 2,
        }
    }
}

/// Vote payload: `SCALE(GenesisHash, set_id, round, message)`.
pub fn vote_payload(genesis: &H256, set_id: SetId, round: RoundNumber, msg: &VoteMessage) -> Vec<u8> {
    (genesis, set_id, round, msg).encode()
}

/// Check-in payload: `SCALE(GenesisHash, seat, window, key_gen)`.
pub fn check_in_payload(genesis: &H256, seat: SeatId, window: u32, key_gen: KeyGen) -> Vec<u8> {
    (genesis, seat, window, key_gen).encode()
}

/// Proof-of-possession payload: `SCALE(GenesisHash, account, KeyHash)`.
pub fn pop_payload<A: Encode>(genesis: &H256, account: &A, key_hash: &KeyHash) -> Vec<u8> {
    (genesis, account, key_hash).encode()
}

/// Emergency re-draw payload: `SCALE(GenesisHash, nonce, finalized number, finalized hash)`.
pub fn emergency_payload(genesis: &H256, nonce: u32, number: BlockNumber, hash: &H256) -> Vec<u8> {
    (genesis, nonce, number, hash).encode()
}

/// The emergency re-draw message (signed by the offline emergency key).
#[derive(Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Debug)]
pub struct EmergencyRedraw {
    pub nonce: u32,
    pub finalized_number: BlockNumber,
    pub finalized_hash: H256,
}

/// Finality threshold for `k` equal-weight members: `k − (k − 1) / 3` (GRANDPA's).
/// 150 → 101, 16 → 11, 4 → 3, 1 → 1, 0 → 0.
pub fn threshold(k: u32) -> u32 {
    if k == 0 {
        return 0;
    }
    k.saturating_sub(k.saturating_sub(1) / 3)
}

/// One precommit inside a certificate.
#[derive(Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Debug)]
pub struct CertPrecommit {
    pub seat: SeatId,
    pub target_hash: H256,
    pub target_number: BlockNumber,
    pub signature: Signature,
}

/// Proof that `target` was finalized by committee `set_id`: at least `threshold(k)` valid
/// precommits for `target` or its descendants. This is also the justification format.
#[derive(Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Debug)]
pub struct FinalityCertificate {
    pub set_id: SetId,
    pub round: RoundNumber,
    pub target_hash: H256,
    pub target_number: BlockNumber,
    pub precommits: Vec<CertPrecommit>,
}

/// Why a certificate was rejected.
#[derive(Clone, Copy, PartialEq, Eq, Encode, Decode, TypeInfo, Debug)]
pub enum CertError {
    NonMember,
    DuplicateSigner,
    BadSignature,
    BelowThreshold,
}

impl FinalityCertificate {
    /// Check the certificate against the members of its set.
    ///
    /// `on_chain(hash, number)` must return true iff that block is the target or a
    /// descendant of it on the chain being checked. Precommits for other blocks are ignored
    /// (not errors). Returns the seats whose precommits counted.
    pub fn check(
        &self,
        genesis: &H256,
        members: &[(SeatId, ConsensusKey)],
        mut on_chain: impl FnMut(&H256, BlockNumber) -> bool,
    ) -> Result<Vec<SeatId>, CertError> {
        let mut seen: Vec<SeatId> = Vec::with_capacity(self.precommits.len());
        let mut signers: Vec<SeatId> = Vec::new();
        for pc in &self.precommits {
            if seen.contains(&pc.seat) {
                return Err(CertError::DuplicateSigner);
            }
            seen.push(pc.seat);
            let Some((_, key)) = members.iter().find(|(s, _)| *s == pc.seat) else {
                return Err(CertError::NonMember);
            };
            if pc.target_number < self.target_number
                || !on_chain(&pc.target_hash, pc.target_number)
            {
                continue;
            }
            let msg = VoteMessage::Precommit(pc.target_hash, pc.target_number);
            let payload = vote_payload(genesis, self.set_id, self.round, &msg);
            if !key.verify(context::FINALITY_VOTE, &payload, &pc.signature) {
                return Err(CertError::BadSignature);
            }
            signers.push(pc.seat);
        }
        let k = u32::try_from(members.len()).unwrap_or(u32::MAX);
        if (signers.len() as u64) < u64::from(threshold(k)) {
            return Err(CertError::BelowThreshold);
        }
        Ok(signers)
    }
}

/// Two different sealed headers by one seat for one slot.
#[derive(Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Debug)]
pub struct BlockEquivocationProof<Header> {
    pub slot: u64,
    pub seat: SeatId,
    pub key_gen: KeyGen,
    pub first: Header,
    pub second: Header,
}

impl<Header: HeaderT<Hash = H256>> BlockEquivocationProof<Header> {
    /// Both headers carry this slot/seat/key_gen, differ, and both seals verify with `key`.
    pub fn check(&self, genesis: &H256, key: &ConsensusKey) -> bool {
        // Compare the headers without their seals (C-L3): two encodings of one signature over
        // one block are one block, not an equivocation.
        let pre = |h: &Header| take_seal(h.clone()).map(|(p, _)| p.hash());
        match (pre(&self.first), pre(&self.second)) {
            (Some(a), Some(b)) if a != b => {}
            _ => return false,
        }
        let want = SiltPreDigest {
            slot: self.slot,
            seat: self.seat,
            key_gen: self.key_gen,
        };
        [&self.first, &self.second]
            .iter()
            .all(|h| check_header_seal(*h, genesis, key) == Some(want))
    }
}

/// Two signed votes by one committee member in one set, round and phase, for different
/// targets.
#[derive(Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, Debug)]
pub struct VoteEquivocationProof {
    pub set_id: SetId,
    pub round: RoundNumber,
    pub seat: SeatId,
    pub first: (VoteMessage, Signature),
    pub second: (VoteMessage, Signature),
}

impl VoteEquivocationProof {
    pub fn check(&self, genesis: &H256, key: &ConsensusKey) -> bool {
        let (a, sa) = &self.first;
        let (b, sb) = &self.second;
        if a.phase() != b.phase() || a.phase() == 2 || a.target() == b.target() {
            return false;
        }
        let pa = vote_payload(genesis, self.set_id, self.round, a);
        let pb = vote_payload(genesis, self.set_id, self.round, b);
        key.verify(context::FINALITY_VOTE, &pa, sa) && key.verify(context::FINALITY_VOTE, &pb, sb)
    }
}

/// Consensus logs deposited under [`SILT_FINALITY_ENGINE_ID`].
#[derive(Clone, PartialEq, Eq, Encode, Decode, TypeInfo, Debug)]
pub enum ConsensusLog {
    /// Committee `set_id` was drawn in this block; it takes over once this block is final.
    #[codec(index = 0)]
    ScheduledChange { set_id: SetId, committee_root: H256, size: u32 },
    /// Emergency re-draw: committee `set_id` takes over when block `enact_at` is imported,
    /// voting from the last finalized block `base`.
    #[codec(index = 1)]
    ForcedChange {
        set_id: SetId,
        committee_root: H256,
        size: u32,
        enact_at: BlockNumber,
        base: (BlockNumber, H256),
    },
}

impl ConsensusLog {
    pub fn to_digest_item(&self) -> DigestItem {
        DigestItem::Consensus(SILT_FINALITY_ENGINE_ID, self.encode())
    }
}

/// Find a Silt finality consensus log in a header.
pub fn find_consensus_log<'a>(
    logs: impl IntoIterator<Item = &'a DigestItem>,
) -> Option<ConsensusLog> {
    logs.into_iter().find_map(|item| match item {
        DigestItem::Consensus(id, data) if *id == SILT_FINALITY_ENGINE_ID => {
            ConsensusLog::decode(&mut &data[..]).ok()
        }
        _ => None,
    })
}

/// `blake2_256(SCALE(members with keys))`, members sorted by seat id.
pub fn committee_root(members: &[(SeatId, KeyGen, ConsensusKey)]) -> H256 {
    H256(sp_core::hashing::blake2_256(&members.encode()))
}

/// Seat status as reported by the runtime API.
#[derive(Clone, Copy, PartialEq, Eq, Encode, Decode, TypeInfo, Debug)]
pub enum SeatState {
    Probation { streak: u8 },
    Ready,
    Active,
    Inactive,
    Slashed,
}

/// What the node needs to know about one of its seats.
#[derive(Clone, PartialEq, Eq, Encode, Decode, TypeInfo, Debug)]
pub struct SeatInfo {
    pub seat: SeatId,
    pub key_gen: KeyGen,
    pub state: SeatState,
    pub last_check_in_window: Option<u32>,
    pub last_seen_epoch: Option<u64>,
}

/// Clock and parameters at a block.
#[derive(Clone, PartialEq, Eq, Encode, Decode, TypeInfo, Debug, Default)]
pub struct ChainClock {
    pub genesis_slot: u64,
    pub current_slot: u64,
    pub current_epoch: u64,
    pub epoch_length: u64,
    pub check_in_window: u64,
}

/// Finality parameters, read by the node.
#[derive(Clone, PartialEq, Eq, Encode, Decode, TypeInfo, Debug, Default)]
pub struct FinalityConfig {
    pub round_period_ms: u64,
    pub cert_note_interval: u32,
    pub committee_size: u32,
}

/// Finality state at a block.
#[derive(Clone, PartialEq, Eq, Encode, Decode, TypeInfo, Debug, Default)]
pub struct FinalityState {
    pub current_set_id: SetId,
    /// Standard change waiting for proof of finality: (set id, change block number).
    pub pending_change: Option<(SetId, BlockNumber)>,
    /// Emergency change: (set id, enact-at block number).
    pub pending_forced: Option<(SetId, BlockNumber)>,
    /// The last forced change enacted: (set id, enacted-at block number, base block).
    pub last_forced: Option<(SetId, BlockNumber, (BlockNumber, H256))>,
    /// The last finalized block proven on chain: (number, hash, slot).
    pub last_noted: (BlockNumber, H256, u64),
}

impl FinalityState {
    /// The set that votes after finalized block `finalized` when `self` is the state at that
    /// block: the pending set if its change block is final, else the current one; a forced
    /// change enacted on the best chain (`best_last_forced`, from the best block's state)
    /// wins. The node's voters follow this (W7 SR-12: it must never go down along a chain).
    pub fn derived_set(
        &self,
        finalized: BlockNumber,
        best_last_forced: Option<(SetId, BlockNumber, (BlockNumber, H256))>,
    ) -> SetId {
        let set = match self.pending_change {
            Some((s, b)) if b <= finalized => s,
            _ => self.current_set_id,
        };
        best_last_forced.map_or(set, |(s, _, _)| set.max(s))
    }
}

sp_api::decl_runtime_apis! {
    /// Silt slots and Silt finality.
    pub trait SiltConsensusApi {
        /// Slot duration in milliseconds.
        fn slot_duration() -> u64;
        /// Genesis hash as recorded on chain (zero before block #1).
        fn genesis_hash() -> H256;
        /// Clock and seat parameters.
        fn clock() -> ChainClock;
        /// The leader of `slot`, evaluated on this block's state.
        fn slot_leader(slot: u64) -> Option<(SeatId, KeyGen, ConsensusKey)>;
        /// A seat's key of generation `key_gen`.
        fn seat_key(seat: SeatId, key_gen: KeyGen) -> Option<ConsensusKey>;
        /// Seats owning these key hashes (current or past generations).
        fn seats_for_keys(keys: Vec<KeyHash>) -> Vec<(KeyHash, SeatInfo)>;
        /// Members of committee `set_id` with the key generation they were drawn with.
        fn committee(set_id: SetId) -> Option<Vec<(SeatId, KeyGen, ConsensusKey)>>;
        /// Finality parameters.
        fn finality_config() -> FinalityConfig;
        /// Finality state.
        fn finality_state() -> FinalityState;
        /// Submit a check-in through the offchain transaction pool.
        fn submit_check_in(seat: SeatId, window: u32, key_gen: KeyGen, signature: Signature) -> bool;
        /// Submit a block-equivocation report through the offchain transaction pool.
        fn submit_block_equivocation_report(proof: BlockEquivocationProof<Block::Header>) -> bool;
        /// Submit a vote-equivocation report through the offchain transaction pool.
        fn submit_vote_equivocation_report(proof: VoteEquivocationProof) -> bool;
    }
}

/// Inherent data error for `note_finality`.
#[derive(Encode, Decode, Debug, Clone, PartialEq, Eq, TypeInfo)]
pub enum InherentError {
    InvalidCertificate,
}

impl sp_inherents::IsFatalError for InherentError {
    fn is_fatal_error(&self) -> bool {
        true
    }
}

/// Node-side provider of the `note_finality` inherent.
#[cfg(feature = "std")]
pub struct InherentDataProvider(pub Option<FinalityCertificate>);

#[cfg(feature = "std")]
#[async_trait::async_trait]
impl sp_inherents::InherentDataProvider for InherentDataProvider {
    async fn provide_inherent_data(
        &self,
        inherent_data: &mut sp_inherents::InherentData,
    ) -> Result<(), sp_inherents::Error> {
        if let Some(cert) = &self.0 {
            inherent_data.put_data(INHERENT_IDENTIFIER, cert)?;
        }
        Ok(())
    }

    async fn try_handle_error(
        &self,
        identifier: &sp_inherents::InherentIdentifier,
        _error: &[u8],
    ) -> Option<Result<(), sp_inherents::Error>> {
        if *identifier == INHERENT_IDENTIFIER {
            Some(Err(sp_inherents::Error::Application(
                "invalid finality certificate".into(),
            )))
        } else {
            None
        }
    }
}
