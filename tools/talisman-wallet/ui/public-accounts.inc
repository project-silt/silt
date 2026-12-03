
// Silt's public view of its encrypted account store for the Talisman account sidebar.
// Selection uses the same guarded action as the ordinary account picker.
export function walletAccounts() {
  return {
    selected: state.profile?.address ?? null,
    profiles: state.saved.map(profile => ({
      address: profile.address,
      type: !profile.vault ? "watched" : profile.vault.scheme === "sr25519" ? "sr25519" : "ML-DSA-65"
    }))
  };
}

export function chooseWalletAccount(address) {
  const profile = state.saved.find(item => item.address === address);
  if (!profile || state.busy || profile.account === state.profile?.account) return;
  const picker = $("account-picker");
  picker.value = profile.account;
  picker.dispatchEvent(new Event("change"));
}
