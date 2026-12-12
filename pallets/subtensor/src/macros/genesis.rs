use frame_support::pallet_macros::pallet_section;

/// A [`pallet_section`] that defines the errors for a pallet.
/// This can later be imported into the pallet using [`import_section`].
#[pallet_section]
mod genesis {
    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            // Set initial total issuance from balances
            TotalIssuance::<T>::put(self.balances_issuance);

            // Silt v2: stamp every migration as done. A v2 genesis is already in the current
            // storage format, so none of them may ever run against it (G-C1).
            for name in crate::migrations::UPSTREAM_MIGRATION_NAMES
                .iter()
                .chain(crate::migrations::SILT_MIGRATION_NAMES)
            {
                HasMigrationRun::<T>::insert(name.to_vec(), true);
            }

            // Set start call delay if provided in genesis config
            if let Some(delay) = self.start_call_delay {
                StartCallDelay::<T>::put(delay);
            }

            // Silt: subnet registration opens at the consensus-switch height.
            SubnetRegistrationStartBlock::<T>::put(self.subnet_registration_start_block);

            // Silt: the subnet registration burn floor; 1 SILT on mainnet (verify_v2 checks it).
            assert!(self.network_burn_floor.to_u64() > 0, "the registration floor is above 0");
            NetworkBurnFloor::<T>::put(self.network_burn_floor);

            // Silt: SILT's halving schedule continues mainnet's by height.
            SiltHeightOffset::<T>::put(self.silt_height_offset);

            // Silt: no subnet at genesis (Lee, I-4, Dec 11). There is no root network, so
            // netuid 0 stays unused, and every subnet, netuid 1 included, is registered
            // normally once `SubnetRegistrationStartBlock` is reached (`get_next_netuid`
            // starts at 1).
        }
    }
}
