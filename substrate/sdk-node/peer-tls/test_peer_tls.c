#include "peer_record.h"
#include <assert.h>
#include <string.h>

int main(int argc, char **argv) {
    assert(argc == 5);
    SSL_CTX *a = silt_peer_context(argv[1], argv[2]);
    SSL_CTX *b = silt_peer_context(argv[3], argv[4]);
    assert(a && b);
    SSL *dial = SSL_new(a), *listen = SSL_new(b);
    BIO *left, *right;
    assert(BIO_new_bio_pair(&left, 0, &right, 0));
    SSL_set_bio(dial, left, left);
    SSL_set_bio(listen, right, right);
    SSL_set_connect_state(dial);
    SSL_set_accept_state(listen);
    for (int i = 0; i < 20; ++i) {
        SSL_do_handshake(dial);
        SSL_do_handshake(listen);
        if (SSL_is_init_finished(dial) && SSL_is_init_finished(listen)) break;
    }
    unsigned char pin[48];
    unsigned int len;
    assert(X509_digest(SSL_CTX_get0_certificate(b), EVP_sha384(), pin, &len) && len == 48);
    assert(silt_peer_matches(dial, pin));
    assert(!silt_peer_matches(listen, pin));
    assert(X509_digest(SSL_CTX_get0_certificate(a), EVP_sha384(), pin, &len));
    assert(silt_peer_matches(listen, pin));
    assert(strcmp(SSL_get0_group_name(dial), "X25519MLKEM768") == 0);
    unsigned char genesis[32] = {1}, address[16] = {0};
    unsigned char record[SILT_RECORD_BYTES], signature[SILT_RECORD_SIGNATURE_BYTES];
    address[15] = 1;
    assert(silt_peer_advertise(b, genesis, 1001, address, 30333, record, signature));
    X509 *leaf = SSL_CTX_get0_certificate(b);
    assert(silt_peer_verify_record(leaf, genesis, 1000, record, signature));
    assert(silt_peer_matches(dial, record + 74));
    assert(!silt_peer_verify_record(leaf, genesis, 1001, record, signature));
    assert(!silt_peer_verify_record(SSL_CTX_get0_certificate(a), genesis, 1000, record, signature));
    record[71] ^= 1;
    assert(!silt_peer_verify_record(leaf, genesis, 1000, record, signature));
    SSL_free(dial);
    SSL_free(listen);
    SSL_CTX_free(a);
    SSL_CTX_free(b);
    return 0;
}
