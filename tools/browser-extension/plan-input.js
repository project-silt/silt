const unit = 1_000_000_000n;
const maximum = 0xffff_ffff_ffff_ffffn;

function scaled(input, decimals, label) {
  const text = input.trim();
  if (text.length > 40 || !new RegExp("^\\d+(?:\\.\\d{1," + decimals + "})?$").test(text)) {
    throw new Error("Enter " + label + " as a positive decimal with at most " + decimals + " decimal places.");
  }
  const [whole, fraction = ""] = text.split(".");
  return BigInt(whole) * 10n ** BigInt(decimals) + BigInt(fraction.padEnd(decimals, "0"));
}

export function buyTerms(percent, ceiling, cap, lotSize) {
  const bps = scaled(percent, 2, "the staking percentage");
  const maxSpend = scaled(cap, 9, "the spending cap");
  const perWhole = scaled(ceiling, 9, "the price ceiling");
  const lot = BigInt(lotSize);
  if (bps === 0n || bps > 10000n) throw new Error("Choose a share above 0% and at most 100%.");
  if (lot <= 0n || unit % lot !== 0n) throw new Error("Invalid market lot.");
  const product = perWhole * lot;
  if (product % unit !== 0n) throw new Error("The price must be a whole number of SILT grains per market lot.");
  const maxPrice = product / unit;
  if (maxPrice === 0n || maxPrice > maximum || maxSpend === 0n || maxSpend > maximum) {
    throw new Error("The price and cap must be positive and fit the chain's amount limits.");
  }
  return {bps: Number(bps), maxPrice: String(maxPrice), maxSpend: String(maxSpend), perWhole: String(perWhole)};
}
