// Between the browser's WebAuthn API and the API's passkey routes (IAM-021): the API answers and
// takes every byte as base64url, unpadded, and names the options as the WebAuthn specification
// does, so only the bytes change on the way to `navigator.credentials`.

import type {
	PublicKeyCreationOptions,
	PublicKeyRequestOptions,
	RegisteredCredential,
	SignedCredential,
} from "$lib/api/client";

function fromBase64Url(text: string): Uint8Array<ArrayBuffer> {
	const base64 = text.replace(/-/g, "+").replace(/_/g, "/");
	const binary = atob(base64 + "=".repeat((4 - (base64.length % 4)) % 4));
	const bytes = new Uint8Array(new ArrayBuffer(binary.length));
	for (let at = 0; at < bytes.length; at += 1) bytes[at] = binary.charCodeAt(at);
	return bytes;
}

function toBase64Url(bytes: ArrayBuffer): string {
	let binary = "";
	for (const byte of new Uint8Array(bytes)) binary += String.fromCharCode(byte);
	return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** The options of a registration as `navigator.credentials.create` takes them. */
export function creationOptions(options: PublicKeyCreationOptions): PublicKeyCredentialCreationOptions {
	return {
		...options,
		challenge: fromBase64Url(options.challenge),
		user: { ...options.user, id: fromBase64Url(options.user.id) },
		excludeCredentials: options.excludeCredentials?.map((credential) => ({
			...credential,
			id: fromBase64Url(credential.id),
		})),
	};
}

/** The options of a sign-in as `navigator.credentials.get` takes them. */
export function requestOptions(options: PublicKeyRequestOptions): PublicKeyCredentialRequestOptions {
	return {
		...options,
		challenge: fromBase64Url(options.challenge),
		allowCredentials: options.allowCredentials.map((credential) => ({
			...credential,
			id: fromBase64Url(credential.id),
		})),
	};
}

/** What `navigator.credentials.create` answered, as `POST /auth/passkey/register/finish` takes it. */
export function registered(credential: PublicKeyCredential): RegisteredCredential {
	const response = credential.response as AuthenticatorAttestationResponse;
	return {
		id: credential.id,
		rawId: toBase64Url(credential.rawId),
		type: "public-key",
		response: {
			attestationObject: toBase64Url(response.attestationObject),
			clientDataJSON: toBase64Url(response.clientDataJSON),
			transports: response.getTransports?.(),
		},
	};
}

/** What `navigator.credentials.get` answered, as `POST /auth/passkey/login/finish` takes it. */
export function signed(credential: PublicKeyCredential): SignedCredential {
	const response = credential.response as AuthenticatorAssertionResponse;
	return {
		id: credential.id,
		rawId: toBase64Url(credential.rawId),
		type: "public-key",
		response: {
			authenticatorData: toBase64Url(response.authenticatorData),
			clientDataJSON: toBase64Url(response.clientDataJSON),
			signature: toBase64Url(response.signature),
			userHandle: response.userHandle ? toBase64Url(response.userHandle) : undefined,
		},
	};
}
