"""Use a Bittensor Wallet signer without moving its private key into the Silt wallet."""
from pathlib import Path

from sdk_wallet import local, require


def _public_hex(pair):
    require(int(pair.crypto_type) == 1, "this account requires a Bittensor sr25519 key")
    public = pair.public_key
    if isinstance(public, str):
        public = bytes.fromhex(public.removeprefix("0x"))
    require(public is not None and len(public) == 32, "expected a 32-byte Bittensor public key")
    return bytes(public).hex()


class BittensorSigner:
    """Local key adapter for sdk_wallet. Decryption stays with the wallet provider."""
    def __init__(self, public_key, unlock):
        self.public_key = public_key
        self._unlock = unlock

    @classmethod
    def from_pair(cls, pair):
        return cls(_public_hex(pair), lambda: pair)

    def wallet_command(self, binary, command, data):
        if command == "address":
            return local(binary, "decode-address", "bittensor:" + self.public_key)
        require(command == "sign", "unsupported external signer operation")
        request = {field: data[field] for field in ("genesis", "nonce", "action")}
        prepare = local(binary, "sr-signing-payload", data=request)
        pair = self._unlock()
        require(_public_hex(pair) == self.public_key,
                "the linked wallet key has changed; verify the original public address")
        signature = pair.sign(bytes.fromhex(prepare["payload"].removeprefix("0x")))
        if isinstance(signature, str):
            signature = bytes.fromhex(signature.removeprefix("0x"))
        return local(binary, "assemble-sr25519", data={
            **request, "public_key": self.public_key, "signature": bytes(signature).hex(),
        })


def open_keystore(descriptor):
    try:
        from bittensor_wallet import Wallet
    except ImportError as error:
        raise ValueError("use the host Python environment containing bittensor-wallet to link or sign") from error
    return Wallet(name=descriptor["name"], hotkey=descriptor.get("hotkey"), path=descriptor["path"])


def _read(wallet, role):
    from bittensor_wallet.errors import KeyFileError, PasswordError, WalletError
    try:
        pair = getattr(wallet, "get_" + role)()
    except (KeyFileError, PasswordError, WalletError) as error:
        raise ValueError(f"could not unlock or read the linked Bittensor {role}") from error
    require(int(pair.crypto_type) == 1, "this wallet link requires an sr25519 key")
    return pair


def link_descriptor(args, binary):
    role = "hotkey" if args.bittensor_hotkey else "coldkey"
    directory = Path(args.bittensor_path or "~/.bittensor/wallets").expanduser().resolve()
    descriptor = {"path": str(directory), "name": args.bittensor_name, "hotkey": args.bittensor_hotkey, "role": role}
    wallet = open_keystore(descriptor)
    require(getattr(wallet, role + "_file").exists_on_device(), f"no {role} in the selected Bittensor wallet")
    public_file = getattr(wallet, role + "pub_file", None)
    # Some Bittensor coldkeypub files only contain an SS58 address.
    public_role = role + "pub" if public_file is not None and public_file.exists_on_device() else role
    address = _read(wallet, public_role).ss58_address
    require(not args.expect_address or address == args.expect_address,
            "selected key differs from the expected Bittensor address")
    identity = local(binary, "decode-address", "bittensor:" + address)
    require(identity["bittensor_address"] == address, "expected a prefix-42 Bittensor address")
    return descriptor, identity


def linked_signer(descriptor, public_key):
    role = descriptor.get("role")
    require(role in ("coldkey", "hotkey"), "invalid Bittensor wallet role")
    wallet = open_keystore(descriptor)
    return BittensorSigner(public_key, lambda: _read(wallet, role))
