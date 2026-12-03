# Private miner and grader connections

A subnet can encrypt job inputs and results between the grader and the miner it enrolled. For example, a grader sending a private calculation can sign its request with its on-chain subnet work key, send it through an authenticated tunnel, and verify the miner’s signed answer. Only the grade commitment and its later reveal go on-chain in the example below.

## Connect two operators

The two small HAProxy configurations carry ordinary TCP application traffic. A subnet using an HTTP worker can keep its HTTP handlers. Use a build of HAProxy with OpenSSL support for TLS 1.3, hybrid X25519MLKEM768 key exchange and ML-DSA-65 signatures. Use separate credentials for transport and signing jobs.

1. The miner and grader each obtain an ML-DSA-65 endpoint certificate. The miner certificate includes the DNS name the grader will verify. Enroll one dedicated certificate authority per operator or use a private authority that issues credentials only to authorized operators for that role. Exchange and authenticate the public CA material during enrollment. Keep the CA private keys offline. Place only the endpoint's certificate chain and private key in a protected `/link/identity.pem`. Place the approved remote CA certificate in `/link/peer-ca.pem`.
2. On the miner's machine, bind the actual worker to `127.0.0.1:8080` and run HAProxy with the miner configuration. The miner exposes only the authenticated port `8443`. Both processes must share a network namespace for the loopback connection. [Miner configuration](private-work/miner.cfg)
3. On the grader's machine, fill in `@MINER_HOST@` and `@MINER_CERT_NAME@` in the grader configuration using the enrolled address and expected certificate DNS name. Start HAProxy with that configuration and point the grader at `127.0.0.1:18080`. Restrict local access to trusted applications. HAProxy verifies the miner's certificate and presents the grader's credential. The miner requires a certificate from its enrolled grader authority before forwarding the connection. [Grader configuration](private-work/grader.cfg.in)
4. Authenticate each job and result using the work keys in the finalized subnet roster. Check the request identity, freshness, response binding and replay state. The tunnel authenticates its two network endpoints. The signed messages tell the subnet which enrolled work keys handled this task. [Work signing API](../../substrate/clients/PRIVATE-WORK.md)

Save the applicable prepared configuration under `/etc/haproxy/silt-work.cfg`. On each host, check it before starting the gateway.

```sh
haproxy -c -f /etc/haproxy/silt-work.cfg
haproxy -db -f /etc/haproxy/silt-work.cfg
```

The miner and grader each see the data they process. Protect any logs, persistent datasets and result storage separately. Once the grade is revealed on-chain it is public. Certificate renewal and removal belong to the subnet operators. Removing a trust entry requires reloading the gateways and closing any already authenticated connections.

## Repeat the local rehearsal

With the matching v32 operator image, native wallet with work-sign support, and TLS laboratory image built, run the following from the Silt repository. The runner starts an isolated chain, enrolls the two work keys, and makes an actual HTTP request through mutually authenticated gateways on an internal Docker bridge. It leaves the public native peer network and other subnets untouched.

```sh
python3 substrate/localnet/sdk_private_subnet_work.py --private-link \
  --image silt-sdk:quantum-tools-v32 --wallet "$SILT_WALLET_BIN" \
  --output /tmp/silt-private-job.json
```

The `SILT_WORKER_IMAGE` environment variable selects the worker application image (default `silt-sdk:quantum-tools-v32`). `SILT_WORK_TLS_IMAGE` selects the HAProxy image (default `silt-test:transport`). The test credentials are generated for the run and removed at cleanup. [TLS laboratory build](docker/TransportLab.Dockerfile) · [Recorded subnet work and transport checks](../../substrate/localnet/verified-sdk-v32-private-worker-link.json)
