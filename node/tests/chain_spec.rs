use sp_core::sr25519;

use node_subtensor::chain_spec::*;

#[test]
fn test_get_from_seed() {
    let seed = "WoOt";
    let pare = get_from_seed::<sr25519::Public>(seed);
    let expected = "5Gj3QEiZaFJPFK1yN4Lkj6FLM4V7GEBCewVBVniuvZ75S2Fd";
    assert_eq!(pare.to_string(), expected);
}

#[test]
#[should_panic(expected = "static values are valid; qed: InvalidFormat")]
fn test_get_from_seed_panics() {
    let bad_seed = "";
    get_from_seed::<sr25519::Public>(bad_seed);
}

#[test]
fn test_get_account_id_from_seed() {
    let seed = "WoOt";
    let account_id = get_account_id_from_seed::<sr25519::Public>(seed);
    let expected = "5Gj3QEiZaFJPFK1yN4Lkj6FLM4V7GEBCewVBVniuvZ75S2Fd";
    assert_eq!(account_id.to_string(), expected);
}

#[test]
#[should_panic(expected = "static values are valid; qed: InvalidFormat")]
fn test_get_account_id_from_seed_panics() {
    let bad_seed = "";
    get_account_id_from_seed::<sr25519::Public>(bad_seed);
}

#[test]
fn dev_seat_keys_are_distinct_and_full_size() {
    let one = dev_seat_public("One");
    assert_eq!(one.len(), 1952);
    assert_ne!(one, dev_seat_public("Two"));
    assert_ne!(one, dev_seat_public("Emergency"));
}

#[test]
fn built_in_chains_have_seats() {
    for id in ["dev", "local", "silt-local-fast", "silt-local-long"] {
        let setup = localnet::SeatsSetup::by_id(id).unwrap();
        let g = localnet::localnet_genesis(&setup);
        let n = g["seats"]["initialSeats"].as_array().unwrap().len();
        assert_eq!(n, setup.seats.len(), "{id}");
        assert!(n >= setup.committee_size as usize, "{id}");
    }
    assert_eq!(localnet::SeatsSetup::local_fast().seats.len(), 24);
}
