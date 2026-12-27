<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Pencil, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { organizationsApi, ssoApi, type Organization, type SsoProvider, type SsoProviderBody } from "$lib/api/client";

	// The SSO providers of the instance (IAM-016, IAM-017): one speaks OpenID Connect, the other
	// SAML 2.0. Their secrets are never answered, so an edit sends the settings of the protocol
	// again only where they are typed again.
	type ProviderValues = {
		protocol: "oidc" | "saml";
		replace: boolean;
		provider_id: string;
		issuer: string;
		domain: string;
		organization_id: string;
		client_id: string;
		client_secret: string;
		authorization_url: string;
		token_url: string;
		userinfo_url: string;
		scopes: string;
		idp_metadata_xml: string;
		idp_sso_url: string;
		idp_certificate: string;
		sp_entity_id: string;
		sp_signing_key: string;
		sp_signing_certificate: string;
		sp_decryption_key: string;
		sp_encryption_certificate: string;
		name_id_format: string;
		request_binding: "" | "redirect" | "post";
		sign_authn_requests: boolean;
		require_signed_assertions: boolean;
		require_signed_metadata: boolean;
		force_authn: boolean;
		allow_create: boolean;
	};

	const empty: ProviderValues = {
		protocol: "oidc",
		replace: false,
		provider_id: "",
		issuer: "",
		domain: "",
		organization_id: "",
		client_id: "",
		client_secret: "",
		authorization_url: "",
		token_url: "",
		userinfo_url: "",
		scopes: "openid email profile",
		idp_metadata_xml: "",
		idp_sso_url: "",
		idp_certificate: "",
		sp_entity_id: "",
		sp_signing_key: "",
		sp_signing_certificate: "",
		sp_decryption_key: "",
		sp_encryption_certificate: "",
		name_id_format: "",
		request_binding: "",
		sign_authn_requests: false,
		require_signed_assertions: false,
		require_signed_metadata: false,
		force_authn: false,
		allow_create: true,
	};

	const providers = useQuery(() => ssoApi.listProviders());
	const organizations = useQuery(() => organizationsApi.list());
	const organizationOptions = $derived(
		(organizations.data ?? []).map((organization: Organization) => ({ value: organization.id, label: organization.name })),
	);

	let editing = $state<SsoProvider | null>(null);
	let values = $state<ProviderValues>({ ...empty });

	const columns: Column<SsoProvider>[] = [
		{ label: "Provider", value: (provider) => provider.provider_id, class: "font-medium" },
		{ label: "Protocol", value: (provider) => provider.protocol.toUpperCase() },
		{ label: "Issuer", value: (provider) => provider.issuer, class: "font-mono text-xs" },
		{ label: "Email domain", value: (provider) => provider.domain },
	];

	const fields = $derived.by((): Field<ProviderValues>[] => {
		const common: Field<ProviderValues>[] = [
			{
				kind: "select",
				name: "protocol",
				label: "Protocol",
				options: [
					{ value: "oidc", label: "OpenID Connect" },
					{ value: "saml", label: "SAML 2.0" },
				],
			},
		];
		if (editing) {
			common.push({
				kind: "toggle",
				name: "replace",
				label: "Replace the settings of the protocol",
				help: "The secret and the keys are never shown again: type the settings of the protocol again to change them. Leave it off to change the issuer, the domain or the organization alone.",
			});
		} else {
			common.push({
				kind: "text",
				name: "provider_id",
				label: "Provider ID",
				required: true,
				placeholder: "corp-idp",
				help: "Lowercase letters, digits and dashes: the sign-in URL is made from it.",
			});
		}
		common.push(
			{
				kind: "text",
				name: "issuer",
				label: "Issuer",
				required: true,
				help: "OpenID Connect: its issuer URL. SAML: the entity ID of the identity provider.",
			},
			{
				kind: "text",
				name: "domain",
				label: "Email domain",
				required: true,
				placeholder: "example.com",
				help: "Only an address of this domain signs in with this provider.",
			},
			{
				kind: "select",
				name: "organization_id",
				label: "Organization",
				options: organizationOptions,
				placeholder: "None",
				help: "Users join it when they first sign in. With None they join the only organization, and no organization when there are several.",
			},
		);
		if (values.protocol === "oidc") {
			return [
				...common,
				{ kind: "text", name: "client_id", label: "Client ID", required: !editing || values.replace },
				{
					kind: "secret",
					name: "client_secret",
					label: "Client secret",
					required: !editing || values.replace,
					help: editing ? "Type it again, with the other settings, to replace them." : undefined,
				},
				{ kind: "text", name: "authorization_url", label: "Authorization URL", required: !editing || values.replace, placeholder: "https://idp.example.com/authorize" },
				{ kind: "text", name: "token_url", label: "Token URL", required: !editing || values.replace, placeholder: "https://idp.example.com/token" },
				{ kind: "text", name: "userinfo_url", label: "Userinfo URL (optional)" },
				{ kind: "text", name: "scopes", label: "Scopes", placeholder: "openid email profile" },
			];
		}
		return [
			...common,
			{
				kind: "code",
				name: "idp_metadata_xml",
				label: "Identity provider metadata (XML)",
				placeholder: "<EntityDescriptor>…",
				help: "Or give the sign-on URL and the certificate below.",
			},
			{ kind: "text", name: "idp_sso_url", label: "Identity provider sign-on URL", placeholder: "https://idp.example.com/sso" },
			{ kind: "code", name: "idp_certificate", label: "Identity provider certificate (PEM)", placeholder: "-----BEGIN CERTIFICATE-----" },
			{ kind: "text", name: "sp_entity_id", label: "Entity ID of the panel (optional)", help: "Its metadata URL by default." },
			{ kind: "code", name: "sp_signing_key", label: "Signing key of the panel (PEM, optional)", help: "Signs the sign-in requests." },
			{ kind: "code", name: "sp_signing_certificate", label: "Signing certificate of the panel (PEM, optional)" },
			{ kind: "code", name: "sp_decryption_key", label: "Decryption key of the panel (PEM, optional)", help: "Opens the assertions the identity provider encrypts." },
			{ kind: "code", name: "sp_encryption_certificate", label: "Encryption certificate of the panel (PEM, optional)" },
			{ kind: "text", name: "name_id_format", label: "Name ID format (optional)", help: "An email address by default." },
			{
				kind: "select",
				name: "request_binding",
				label: "How the sign-in request is sent",
				options: [
					{ value: "redirect", label: "HTTP-Redirect" },
					{ value: "post", label: "HTTP-POST" },
				],
				placeholder: "HTTP-Redirect (the default)",
			},
			{ kind: "toggle", name: "sign_authn_requests", label: "Sign the sign-in requests" },
			{ kind: "toggle", name: "require_signed_assertions", label: "Require a signature on each assertion" },
			{ kind: "toggle", name: "require_signed_metadata", label: "Require signed metadata" },
			{ kind: "toggle", name: "force_authn", label: "Ask the identity provider to sign the user in again" },
			{ kind: "toggle", name: "allow_create", label: "Let the identity provider create a new identifier for the user" },
		];
	});

	function read(provider: SsoProvider): ProviderValues {
		return { ...empty, protocol: provider.protocol, issuer: provider.issuer, domain: provider.domain, organization_id: provider.organization_id ?? "" };
	}

	function bodyOf(typed: ProviderValues): SsoProviderBody {
		const text = (value: string) => value.trim();
		const common = {
			issuer: text(typed.issuer),
			domain: text(typed.domain),
			...(text(typed.organization_id) ? { organization_id: text(typed.organization_id) } : {}),
		};
		if (editing && !typed.replace) return common;
		if (typed.protocol === "oidc") {
			return {
				...common,
				oidc: {
					client_id: text(typed.client_id),
					client_secret: typed.client_secret,
					authorization_url: text(typed.authorization_url),
					token_url: text(typed.token_url),
					...(text(typed.userinfo_url) ? { userinfo_url: text(typed.userinfo_url) } : {}),
					...(text(typed.scopes) ? { scopes: text(typed.scopes) } : {}),
				},
			};
		}
		return {
			...common,
			saml: {
				...(typed.idp_metadata_xml.trim() ? { idp_metadata_xml: typed.idp_metadata_xml } : {}),
				...(text(typed.idp_sso_url) ? { idp_sso_url: text(typed.idp_sso_url) } : {}),
				...(typed.idp_certificate.trim() ? { idp_certificate: typed.idp_certificate } : {}),
				...(text(typed.sp_entity_id) ? { sp_entity_id: text(typed.sp_entity_id) } : {}),
				...(typed.sp_signing_key.trim() ? { sp_signing_key: typed.sp_signing_key } : {}),
				...(typed.sp_signing_certificate.trim() ? { sp_signing_certificate: typed.sp_signing_certificate } : {}),
				...(typed.sp_decryption_key.trim() ? { sp_decryption_key: typed.sp_decryption_key } : {}),
				...(typed.sp_encryption_certificate.trim() ? { sp_encryption_certificate: typed.sp_encryption_certificate } : {}),
				...(text(typed.name_id_format) ? { name_id_format: text(typed.name_id_format) } : {}),
				request_binding: typed.request_binding === "" ? undefined : typed.request_binding,
				sign_authn_requests: typed.sign_authn_requests,
				require_signed_assertions: typed.require_signed_assertions,
				require_signed_metadata: typed.require_signed_metadata,
				force_authn: typed.force_authn,
				allow_create: typed.allow_create,
			},
		};
	}

	function createBodyOf(typed: ProviderValues): Parameters<typeof ssoApi.createProvider>[0] {
		const body = bodyOf(typed);
		return {
			provider_id: typed.provider_id.trim(),
			issuer: body.issuer ?? typed.issuer.trim(),
			domain: body.domain ?? typed.domain.trim(),
			...(body.organization_id != null ? { organization_id: body.organization_id } : {}),
			...(body.oidc ? { oidc: body.oidc } : {}),
			...(body.saml ? { saml: body.saml } : {}),
		};
	}

	const saveMut = useMutation(
		(typed: ProviderValues) =>
			editing
				? ssoApi.updateProvider(editing.provider_id, bodyOf(typed))
				: ssoApi.createProvider(createBodyOf(typed)),
		{
			onSuccess: () => {
				values = { ...empty };
				editing = null;
				providers.refetch();
			},
		},
	);

	const deleteMut = useMutation(
		(providerId: string) => ssoApi.deleteProvider(providerId),
		{
			onSuccess: (_: unknown, providerId: string) => {
				if (editing?.provider_id === providerId) editing = null;
				providers.refetch();
			},
		},
	);
</script>

{#if editing}
	<dl class="grid gap-x-6 gap-y-1 text-sm sm:grid-cols-[auto_1fr]">
		<dt class="text-muted-foreground">Sign-in URL</dt>
		<dd class="font-mono text-xs">{window.location.origin}/api/v1/sso/{editing.provider_id}/login</dd>
		{#if editing.metadata_url}
			<dt class="text-muted-foreground">Metadata URL</dt>
			<dd class="font-mono text-xs">{editing.metadata_url}</dd>
			<dt class="text-muted-foreground">Assertion consumer URL</dt>
			<dd class="font-mono text-xs">{editing.acs_url}</dd>
			<dt class="text-muted-foreground">Entity ID of the panel</dt>
			<dd class="font-mono text-xs">{editing.sp_entity_id}</dd>
		{/if}
	</dl>
	<p class="text-sm text-muted-foreground">Give the SAML addresses to the identity provider, in its application for the panel.</p>
{/if}

<div class="flex flex-col gap-3 rounded-lg border p-4">
	<ResourceForm
		{fields}
		bind:values
		title={editing ? `Edit ${editing.provider_id}` : "Add an SSO provider"}
		submitLabel="Save"
		pending={saveMut.isPending}
		error={saveMut.error}
		fieldErrors={saveMut.fields}
		onsubmit={(typed) => saveMut.mutate(typed)}
		oncancel={() => { editing = null; values = { ...empty }; saveMut.reset(); }}
	/>
	{#if saveMut.isSuccess}
		<p role="status" class="text-sm text-emerald-600">Saved.</p>
	{/if}
</div>

<ResourceTable
	{columns}
	rows={providers.data}
	loading={providers.isLoading}
	error={providers.error}
	emptyText="No SSO provider yet."
	onRetry={() => providers.refetch()}
>
	{#snippet actions(provider)}
		<Button
			variant="ghost"
			size="sm"
			onclick={() => { editing = provider; values = read(provider); saveMut.reset(); }}
			aria-label="Edit {provider.provider_id}"
			title="Edit"
		>
			<Pencil class="size-4" />
		</Button>
		<Button variant="ghost" size="sm" disabled={deleteMut.isPending} onclick={() => deleteMut.mutate(provider.provider_id)} aria-label="Delete {provider.provider_id}" title="Delete">
			<Trash2 class="size-4 text-destructive" />
		</Button>
	{/snippet}
</ResourceTable>
