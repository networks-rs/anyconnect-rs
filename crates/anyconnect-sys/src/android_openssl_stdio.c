#include "android_openssl_stdio.h"

#ifdef OPENSSL_NO_STDIO

static int file_create(BIO *bio)
{
	BIO_set_init(bio, 0);
	BIO_set_data(bio, NULL);
	BIO_set_shutdown(bio, BIO_NOCLOSE);
	return 1;
}

static int file_destroy(BIO *bio)
{
	FILE *stream;

	if (!bio)
		return 0;
	stream = BIO_get_data(bio);
	if (stream && BIO_get_shutdown(bio) == BIO_CLOSE)
		fclose(stream);
	BIO_set_data(bio, NULL);
	BIO_set_init(bio, 0);
	return 1;
}

static int file_read(BIO *bio, char *buffer, int length)
{
	FILE *stream = BIO_get_data(bio);
	size_t count;

	if (!stream || !buffer || length <= 0)
		return 0;
	count = fread(buffer, 1, (size_t)length, stream);
	return count ? (int)count : (ferror(stream) ? -1 : 0);
}

static long file_ctrl(BIO *bio, int command, long number, void *pointer)
{
	FILE *stream = BIO_get_data(bio);
	(void)pointer;

	if (!stream)
		return 0;
	switch (command) {
	case BIO_CTRL_RESET:
		clearerr(stream);
		return fseek(stream, number, SEEK_SET) == 0;
	case BIO_C_FILE_SEEK:
		return fseek(stream, number, SEEK_SET);
	case BIO_C_FILE_TELL:
		return ftell(stream);
	case BIO_CTRL_EOF:
		return feof(stream);
	case BIO_CTRL_FLUSH:
		return fflush(stream) == 0;
	case BIO_CTRL_GET_CLOSE:
		return BIO_get_shutdown(bio);
	case BIO_CTRL_SET_CLOSE:
		BIO_set_shutdown(bio, (int)number);
		return 1;
	default:
		return 0;
	}
}

static BIO_METHOD *file_method(void)
{
	static BIO_METHOD *method;

	if (!method) {
		method = BIO_meth_new(BIO_TYPE_FILE, "anyconnect-rs stdio");
		if (!method || !BIO_meth_set_create(method, file_create) ||
		    !BIO_meth_set_destroy(method, file_destroy) ||
		    !BIO_meth_set_read(method, file_read) ||
		    !BIO_meth_set_ctrl(method, file_ctrl)) {
			BIO_meth_free(method);
			method = NULL;
		}
	}
	return method;
}

BIO *BIO_new_fp(FILE *stream, int close_flag)
{
	BIO *bio;

	if (!stream || !(bio = BIO_new(file_method())))
		return NULL;
	BIO_set_data(bio, stream);
	BIO_set_init(bio, 1);
	BIO_set_shutdown(bio, close_flag);
	return bio;
}

PKCS12 *d2i_PKCS12_fp(FILE *stream, PKCS12 **value)
{
	BIO *bio = BIO_new_fp(stream, BIO_NOCLOSE);
	PKCS12 *result = bio ? d2i_PKCS12_bio(bio, value) : NULL;
	BIO_free(bio);
	return result;
}

EVP_PKEY *d2i_PrivateKey_fp(FILE *stream, EVP_PKEY **value)
{
	BIO *bio = BIO_new_fp(stream, BIO_NOCLOSE);
	EVP_PKEY *result = bio ? d2i_PrivateKey_bio(bio, value) : NULL;
	BIO_free(bio);
	return result;
}

X509_SIG *d2i_PKCS8_fp(FILE *stream, X509_SIG **value)
{
	BIO *bio = BIO_new_fp(stream, BIO_NOCLOSE);
	X509_SIG *result = bio ? d2i_PKCS8_bio(bio, value) : NULL;
	BIO_free(bio);
	return result;
}

#endif
