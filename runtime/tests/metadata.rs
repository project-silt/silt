#![allow(clippy::indexing_slicing)]

use frame_metadata::RuntimeMetadata;
use node_subtensor_runtime::Runtime;
use scale_info::TypeDef;

fn is_pallet_error(segments: &[String]) -> bool {
    let pallet_list: Vec<&str> = vec![
        "pallet_admin_utils",
        "pallet_subtensor_collective",
        "pallet_commitments",
        "pallet_subtensor",
    ];

    if segments.len() != 3 {
        false
    } else {
        pallet_list.contains(&segments[0].as_str())
            && segments[1] == "pallet"
            && segments[2] == "Error"
    }
}

// test make sure all errors are documented
#[test]
fn test_metadata() {
    let metadata = Runtime::metadata().1;
    // current metadata version should be 14
    assert!(matches!(metadata, RuntimeMetadata::V14(_)));

    if let RuntimeMetadata::V14(value) = metadata {
        let types = value.types.types;
        for ty in types.iter() {
            let segments = &ty.ty.path.segments;
            if is_pallet_error(segments) {
                // error call and event should be enum type
                assert!(matches!(ty.ty.type_def, TypeDef::Variant(_)));
                if let TypeDef::Variant(variants) = &ty.ty.type_def {
                    // check docs not empty
                    for variant in variants.variants.iter() {
                        // print name make it easier to find out failed item
                        println!("{}", variant.name);
                        assert!(!variant.docs.is_empty());
                        assert!(!variant.docs[0].is_empty());
                    }
                }
            }
        }
    };
}

// R10-L4 (rc11): the events removed with gamma credits keep `RetiredEvent<index>` placeholders
// (named by index, so the no_price_reads guard finds no gamma word), so every later event
// decodes at the index it had on the testnet before spec 503.
#[test]
fn retired_gamma_events_keep_event_indices() {
    let RuntimeMetadata::V14(meta) = Runtime::metadata().1 else {
        panic!("metadata v14")
    };
    let index_of = |pallet: &str, variant: &str| -> u8 {
        let p = meta.pallets.iter().find(|p| p.name == pallet).expect("pallet");
        let ty = p.event.as_ref().expect("events").ty.id;
        let TypeDef::Variant(v) = &meta.types.types[ty as usize].ty.type_def else {
            panic!("event enum")
        };
        v.variants
            .iter()
            .find(|x| x.name == variant)
            .unwrap_or_else(|| panic!("{pallet}::{variant}"))
            .index
    };
    for (variant, index) in [
        ("RetiredEvent133", 133),
        ("RetiredEvent140", 140),
        ("ServiceSet", 141),
        ("RetiredEvent143", 143),
        ("MaxTimelockedCommitsPerHotkeySet", 145),
        ("RetiredEvent149", 149),
        ("HotkeyDisassociated", 150),
    ] {
        assert_eq!(index_of("SubtensorModule", variant), index, "{variant}");
    }
    for (variant, index) in [
        ("HashedAccountsToggled", 5),
        ("RetiredEvent6", 6),
        ("HashedAccountRegistrationDepositSet", 9),
        ("RetiredEvent10", 10),
    ] {
        assert_eq!(index_of("AdminUtils", variant), index, "{variant}");
    }
}
