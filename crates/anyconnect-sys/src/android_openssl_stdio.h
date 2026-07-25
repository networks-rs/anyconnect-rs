#ifndef ANYCONNECT_RS_ANDROID_OPENSSL_STDIO_H
#define ANYCONNECT_RS_ANDROID_OPENSSL_STDIO_H

#include <openssl/bio.h>
#include <openssl/evp.h>
#include <openssl/pkcs12.h>
#include <openssl/x509.h>
#include <stdio.h>

/* openssl-src deliberately configures Android with no-stdio. OpenConnect uses
 * four of the omitted FILE helpers, so provide their normal BIO equivalents
 * without changing the pinned upstream source. */
#ifdef OPENSSL_NO_STDIO
BIO *BIO_new_fp(FILE *stream, int close_flag);
PKCS12 *d2i_PKCS12_fp(FILE *stream, PKCS12 **value);
EVP_PKEY *d2i_PrivateKey_fp(FILE *stream, EVP_PKEY **value);
X509_SIG *d2i_PKCS8_fp(FILE *stream, X509_SIG **value);
#endif

#endif
