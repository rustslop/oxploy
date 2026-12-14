// The links the panel mails (P17.S25): `{admin_url}/accept-invitation?token=…` and
// `{admin_url}/reset-password?token=…` are paths, but the SPA chooses its page by
// the hash of the address, so `main.ts` turns those paths into hash routes before
// the router reads the address (as it does for `/cli-login`). A page then reads the
// token from the query of the router; a link opened as a plain path keeps its
// token in the query of the path, which is read too.

/** The paths a mailed or printed link opens, turned into hash routes. */
export const LINK_PATHS = ["/accept-invitation", "/reset-password", "/cli-login"] as const;

/** The hash route for a link path with its query, or `null` when the path is not one. */
export function hashRouteForLinkPath(pathname: string, search: string): string | null {
	const path = pathname.replace(/\/+$/, "");
	return (LINK_PATHS as readonly string[]).includes(path) ? `/#${path}${search}` : null;
}

/**
 * The token of a link: the query of the hash route the router took the page
 * from first, then the query of the path for a link opened as it is.
 */
export function tokenFromLink(querystring: string, search: string): string {
	return (
		new URLSearchParams(querystring).get("token") ??
		new URLSearchParams(search).get("token") ??
		""
	);
}
