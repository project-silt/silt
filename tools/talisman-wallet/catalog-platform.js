// SPDX-License-Identifier: GPL-3.0-or-later
// The catalog only receives canonical Silt receiving addresses from the wallet.
export const normalizeAddress = (address) => address;
export const isAddressEqual = (left, right) => left === right;
export const uuidV4 = () => crypto.randomUUID();
export const DEBUG = false;
