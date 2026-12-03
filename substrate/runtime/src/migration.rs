//! An existing controller and its replacement each sign once. Escrow, UID and subnet IDs
//! continue to identify the same on-chain records across a handover.
use crate::{
    epochs,
    subnets::{self, AssetId},
    Account,
};
use alloc::string::String;
use codec::{Decode, DecodeWithMemTracking, Encode};
use frame_support::pallet_prelude::*;
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Role {
    SubnetOwner,
    Operator(Account),
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Call {
    Offer {
        asset: AssetId,
        role: Role,
        successor: Account,
    },
    Accept {
        asset: AssetId,
        role: Role,
        previous: Account,
    },
    Cancel {
        asset: AssetId,
        role: Role,
    },
}

impl Call {
    pub(crate) fn asset(&self) -> &AssetId {
        match self {
            Self::Offer { asset, .. } | Self::Accept { asset, .. } | Self::Cancel { asset, .. } => {
                asset
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Offer {
    pub from: Account,
    pub to: Account,
    pub policy_version: u32,
}

#[frame_support::storage_alias]
type Offers = StorageDoubleMap<
    SiltCustodyMigration,
    Blake2_128Concat,
    AssetId,
    Blake2_128Concat,
    Role,
    Offer,
>;

pub fn offer(asset: &AssetId, role: &Role) -> Option<Offer> {
    Offers::get(asset, role)
}

pub(crate) fn dispatch(actor: &Account, height: u32, call: &Call) -> Result<(), String> {
    if !cfg!(feature = "key-migration-v31") {
        return Err("custody migration requires Silt SDK v31".into());
    }
    let asset = call.asset();
    let net = subnets::get(asset).ok_or("unknown subnet")?;
    let role = match call {
        Call::Offer { role, .. } | Call::Accept { role, .. } | Call::Cancel { role, .. } => role,
    };
    let controller = match role {
        Role::SubnetOwner => net.owner,
        Role::Operator(id) => epochs::linked_cold(asset, id)
            .ok_or("expected the stable staking address of a linked operator")?,
    };
    match call {
        Call::Offer { successor, .. } => {
            if *actor != controller || actor == successor || *successor == [0; 32] {
                return Err("current controller and distinct successor required".into());
            }
            Offers::insert(
                asset,
                role,
                Offer {
                    from: *actor,
                    to: *successor,
                    policy_version: net.version,
                },
            );
        }
        Call::Cancel { .. } => {
            if *actor != controller || Offers::take(asset, role).is_none() {
                return Err("no offer from the current controller".into());
            }
        }
        Call::Accept { previous, .. } => {
            let expected = Offer {
                from: *previous,
                to: *actor,
                policy_version: net.version,
            };
            if controller != *previous || offer(asset, role) != Some(expected) {
                return Err(
                    "no matching handover from this controller under the current policy".into(),
                );
            }
            epochs::ensure_current(asset, height)?;
            match role {
                Role::SubnetOwner => subnets::change_owner(asset, actor)?,
                Role::Operator(id) => epochs::change_linked_cold(asset, id, previous, actor)?,
            }
            Offers::remove(asset, role);
        }
    }
    Ok(())
}
