<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Plus, Search, Shield, ShieldCheck, Trash2, X } from "lucide-svelte";
	import { adminUsersApi, usersApi, organizationsApi, ssoApi, type User, type Invitation, type SsoIdentity } from "$lib/api/client";
	import OrgMembers from "$lib/components/shared/OrgMembers.svelte";
	import CustomRoles from "$lib/components/shared/CustomRoles.svelte";
	import ServiceUsers from "$lib/components/shared/ServiceUsers.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";
	import MaturityLabel from "$lib/components/shared/MaturityLabel.svelte";

	let search = $state("");
	let showInvite = $state(false);
	let inviteEmail = $state("");
	let invitePassword = $state("");
	let inviteFirstName = $state("");
	let inviteLastName = $state("");
	let deletingUser = $state<User | null>(null);
	let deleteError = $state("");

	const users = useQuery(() => usersApi.list());

	// plan task 18 — enforce-SSO toggle + org invitations (auth-org area)
	const enforceSso = useQuery(() => ssoApi.getEnforceSso());
	let enforceEnabled = $state(false);
	$effect(() => {
		if (enforceSso.data) enforceEnabled = enforceSso.data.enabled;
	});
	const setEnforceMut = useMutation(
		(enabled: boolean) => ssoApi.setEnforceSso(enabled),
		{ onSuccess: () => enforceSso.refetch() },
	);

	const orgs = useQuery(() => organizationsApi.list());
	const invitations = useQuery(() =>
		(orgs.data?.[0]?.id)
			? organizationsApi.listInvitations(orgs.data[0].id)
			: Promise.resolve([] as Invitation[]),
	);
	let inviteOrgEmail = $state("");
	let inviteOrgRole = $state("member");
	const inviteOrgMut = useMutation(
		() =>
			organizationsApi.inviteMember(orgs.data?.[0]?.id ?? "", {
				email: inviteOrgEmail.trim(),
				role: inviteOrgRole,
			}),
		{
			onSuccess: (r) => {
				inviteOrgEmail = "";
				// Backend returns snake_case invite_url (organization.rs:318).
				if (r.invite_url) {
					void navigator.clipboard.writeText(r.invite_url).catch(() => {});
				}
				invitations.refetch();
			},
		},
	);
	const revokeInviteMut = useMutation(
		(id: string) => organizationsApi.revokeInvitation(orgs.data?.[0]?.id ?? "", id),
		{ onSuccess: () => invitations.refetch() },
	);

	let filtered = $derived(
		(users.data ?? []).filter((u: User) =>
			u.email.toLowerCase().includes(search.toLowerCase()) ||
			(u.first_name + " " + u.last_name).toLowerCase().includes(search.toLowerCase()),
		),
	);

	const inviteMut = useMutation(
		(body: { email: string; password: string; first_name?: string; last_name?: string }) =>
			usersApi.create(body),
		{
			onSuccess: () => {
				users.refetch();
				resetInvite();
			},
		},
	);

	const deleteMut = useMutation(
		(id: string) => usersApi.delete(id),
		{
			onSuccess: () => {
				users.refetch();
				deletingUser = null;
				deleteError = "";
			},
			onError: (err: string) => {
				deleteError = err;
			},
		},
	);

	// Per-user lifecycle (IAM-023/027, P17.S24): ban, unban, force a password reset, impersonate.
	let banningUser = $state<User | null>(null);
	let banReason = $state("");
	let banError = $state("");
	const banMut = useMutation(
		(arg: { id: string; reason: string }) => adminUsersApi.ban(arg.id, arg.reason),
		{
			onSuccess: () => {
				banningUser = null;
				banReason = "";
				users.refetch();
			},
			onError: (err: string) => (banError = err),
		},
	);
	const unbanMut = useMutation((id: string) => adminUsersApi.unban(id), {
		onSuccess: () => users.refetch(),
	});
	let resetUser = $state<User | null>(null);
	const forceResetMut = useMutation((id: string) => adminUsersApi.forcePasswordReset(id), {
		onSuccess: () => (resetUser = null),
	});
	let signOutUser = $state<User | null>(null);
	const signOutMut = useMutation((id: string) => adminUsersApi.signOut(id), {
		onSuccess: () => (signOutUser = null),
	});
	let identityUser = $state<User | null>(null);
	let identities = $state<SsoIdentity[]>([]);
	const identitiesMut = useMutation((id: string) => adminUsersApi.ssoIdentities(id), {
		onSuccess: (data) => (identities = data),
	});
	const unlinkMut = useMutation(
		(arg: { id: string; identity: string }) => adminUsersApi.unlinkSsoIdentity(arg.id, arg.identity),
		{ onSuccess: () => identityUser && identitiesMut.mutate(identityUser.id) },
	);
	let impersonateUser = $state<User | null>(null);
	const impersonateMut = useMutation((id: string) => adminUsersApi.impersonate(id), {
		onSuccess: () => window.location.reload(),
	});

	let pickedOrgId = $state("");
	const effectiveOrgId = $derived(pickedOrgId || orgs.data?.[0]?.id || "");

	function resetInvite() {
		showInvite = false;
		inviteEmail = "";
		invitePassword = "";
		inviteFirstName = "";
		inviteLastName = "";
	}

	function handleInvite() {
		if (!inviteEmail.trim() || !invitePassword.trim()) return;
		inviteMut.mutate({
			email: inviteEmail.trim(),
			password: invitePassword,
			first_name: inviteFirstName.trim() || undefined,
			last_name: inviteLastName.trim() || undefined,
		});
	}

	function formatDate(iso: string): string {
		try {
			return new Date(iso).toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
		} catch {
			return iso;
		}
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Users</h1>
				<div class="flex items-center gap-3">
					{#if enforceSso.data}
				<div class="flex flex-col gap-4">
					<div class="flex items-center justify-between rounded-xl border p-4">
						<div class="flex flex-col">
							<span class="text-sm font-medium">Enforce SSO</span>
							<span class="text-xs text-muted-foreground mt-0.5">When enabled, password and social sign-in are rejected platform-wide.</span>
						</div>
						<MaturityLabel feature="identity" class="min-w-0" />
						<button
							type="button"
							role="switch"
							aria-checked={enforceEnabled}
							aria-label="Toggle enforce SSO"
							class="relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent shadow-sm transition-colors {enforceEnabled ? 'bg-primary' : 'bg-input'}"
							onclick={() => setEnforceMut.mutate(!enforceEnabled)}
						>
							<span class="pointer-events-none block size-4 rounded-full bg-background shadow-lg ring-0 transition-transform {enforceEnabled ? 'translate-x-4' : 'translate-x-0'}"></span>
						</button>
					</div>

					<div class="flex flex-col gap-3 rounded-xl border p-4">
						<span class="text-sm font-medium">Organization invitations</span>
						<div class="flex flex-col sm:flex-row gap-2 sm:items-end">
							<div class="flex flex-col gap-1 flex-1">
								<span class="text-xs text-muted-foreground">Email</span>
								<Input placeholder="teammate@example.com" bind:value={inviteOrgEmail} aria-label="Invite email" />
							</div>
							<select
								class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-sm outline-none"
								bind:value={inviteOrgRole}
								aria-label="Invite role"
							>
								<option value="owner">Owner</option>
								<option value="admin">Admin</option>
								<option value="member">Member</option>
								<option value="user">User</option>
							</select>
							<Button onclick={() => inviteOrgMut.mutate(undefined)} disabled={!inviteOrgEmail.trim() || !orgs.data?.[0] || inviteOrgMut.isPending}>
								{inviteOrgMut.isPending ? "Inviting..." : "Invite"}
							</Button>
						</div>
						{#if inviteOrgMut.error}
							<p class="text-xs text-destructive">{inviteOrgMut.error}</p>
						{/if}
						{#if (invitations.data ?? []).length > 0}
							<div class="flex flex-col gap-1.5">
								{#each invitations.data ?? [] as inv (inv.id)}
									<div class="flex items-center justify-between rounded-lg border px-3 py-2">
										<div class="flex flex-col">
											<span class="text-sm">{inv.email}</span>
											<span class="text-xs text-muted-foreground">{inv.role} · {inv.status}</span>
										</div>
										<Button variant="ghost" size="xs" class="text-muted-foreground hover:text-destructive" onclick={() => revokeInviteMut.mutate(inv.id)} aria-label="Revoke invitation for {inv.email}">Revoke</Button>
									</div>
								{/each}
							</div>
						{/if}
					</div>
				</div>
			{/if}

			<Input class="w-56" placeholder="Search users..." bind:value={search} />
					<Button onclick={() => (showInvite = true)}>
						<Plus class="size-4" />
						Invite User
					</Button>
				</div>
			</div>

			{#if showInvite}
				<div class="rounded-xl border bg-card p-6 flex flex-col gap-4 max-w-lg">
					<div class="flex items-center justify-between">
						<h2 class="text-sm font-semibold">Invite User</h2>
						<Button variant="ghost" size="sm" onclick={resetInvite}>
							<X class="size-4" />
						</Button>
					</div>
					<div class="grid grid-cols-2 gap-3">
						<div class="flex flex-col gap-2">
							<Label for="inv-first">First name</Label>
							<Input id="inv-first" bind:value={inviteFirstName} placeholder="John" />
						</div>
						<div class="flex flex-col gap-2">
							<Label for="inv-last">Last name</Label>
							<Input id="inv-last" bind:value={inviteLastName} placeholder="Doe" />
						</div>
					</div>
					<div class="flex flex-col gap-2">
						<Label for="inv-email">Email</Label>
						<Input id="inv-email" type="email" bind:value={inviteEmail} placeholder="user@example.com" />
					</div>
					<div class="flex flex-col gap-2">
						<Label for="inv-pw">Password</Label>
						<Input id="inv-pw" type="password" bind:value={invitePassword} placeholder="Minimum 8 characters" />
					</div>
					{#if inviteMut.isError}
						<p class="text-xs text-red-500">{inviteMut.error ?? "Failed to create user"}</p>
					{/if}
					<div class="flex items-center gap-2">
						<Button onclick={handleInvite} disabled={!inviteEmail.trim() || !invitePassword.trim() || inviteMut.isPending}>
							{inviteMut.isPending ? "Creating..." : "Create User"}
						</Button>
						<Button variant="outline" onclick={resetInvite}>Cancel</Button>
					</div>
				</div>
			{/if}

			{#if deletingUser}
				<div class="rounded-xl border border-red-200 bg-card p-6 flex flex-col gap-4 max-w-lg">
					<h2 class="text-sm font-semibold text-red-600">Delete User</h2>
					<p class="text-sm text-muted-foreground">
						Are you sure you want to delete <strong>{deletingUser.first_name} {deletingUser.last_name}</strong> ({deletingUser.email})? This action cannot be undone.
					</p>
					{#if deleteError}
						<p class="text-xs text-red-500">{deleteError}</p>
					{/if}
					<div class="flex items-center gap-2">
						<Button variant="destructive" onclick={() => deleteMut.mutate(deletingUser!.id)} disabled={deleteMut.isPending}>
							{deleteMut.isPending ? "Deleting..." : "Delete User"}
						</Button>
						<Button variant="outline" onclick={() => { deletingUser = null; deleteError = ""; }}>Cancel</Button>
					</div>
				</div>
			{/if}

			{#if identityUser}
				<div class="rounded-xl border bg-card p-6 flex flex-col gap-3 max-w-lg">
					<h2 class="text-sm font-semibold">SSO identities of {identityUser.email}</h2>
					<p class="text-sm text-muted-foreground">Unlinking also signs the user out everywhere.</p>
					{#each identities as identity (identity.id)}
						<div class="flex items-center justify-between gap-2 text-sm">
							<span class="break-all">{identity.provider}, linked {new Date(identity.created_at).toLocaleDateString()}</span>
							<Button variant="outline" size="xs" disabled={unlinkMut.isPending} onclick={() => unlinkMut.mutate({ id: identityUser!.id, identity: identity.id })}>Unlink</Button>
						</div>
					{:else}
						<p class="text-sm text-muted-foreground">{identitiesMut.isPending ? "Loading..." : "No linked identity."}</p>
					{/each}
					{#if identitiesMut.error || unlinkMut.error}<p role="alert" class="text-sm text-destructive">{identitiesMut.error || unlinkMut.error}</p>{/if}
					<Button variant="outline" class="w-fit" onclick={() => (identityUser = null)}>Close</Button>
				</div>
			{/if}

			{#if banningUser}
				<div class="rounded-xl border border-red-200 bg-card p-6 flex flex-col gap-4 max-w-lg">
					<h2 class="text-sm font-semibold text-red-600">Ban {banningUser.first_name} {banningUser.last_name} ({banningUser.email})?</h2>
					<p class="text-sm text-muted-foreground">A banned user cannot sign in, and their live sessions are revoked.</p>
					<div class="flex flex-col gap-2">
						<Label for="ban-reason">Ban reason</Label>
						<Input id="ban-reason" bind:value={banReason} placeholder="Why is this account banned?" />
					</div>
					{#if banError}<p class="text-xs text-red-500">{banError}</p>{/if}
					<div class="flex items-center gap-2">
						<Button variant="destructive" onclick={() => banReason.trim() && banMut.mutate({ id: banningUser!.id, reason: banReason.trim() })} disabled={banMut.isPending || !banReason.trim()}>Ban user</Button>
						<Button variant="outline" onclick={() => { banningUser = null; banError = ""; }}>Cancel</Button>
					</div>
				</div>
			{/if}

			{#if users.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(4) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if filtered.length === 0}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Shield class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">
						{search ? "No users match your search" : "No users found"}
					</p>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">User</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Role</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">2FA</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Joined</th>
								<th class="text-right px-5 py-3 font-medium text-muted-foreground">Actions</th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each filtered as user (user.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3">
										<div class="flex items-center gap-3">
											<div class="size-8 rounded-full bg-muted flex items-center justify-center text-xs font-medium">
												{(user.first_name?.[0] ?? "").toUpperCase()}{(user.last_name?.[0] ?? "").toUpperCase()}
											</div>
											<div class="flex flex-col min-w-0">
												<span class="font-medium truncate">{user.first_name} {user.last_name}</span>
												<span class="text-xs text-muted-foreground">{user.email}</span>
											</div>
										</div>
									</td>
									<td class="px-5 py-3">
										<span class="inline-flex items-center gap-1.5 text-xs px-2 py-0.5 rounded-full {user.is_admin ? 'bg-primary/10 text-primary' : 'bg-muted text-muted-foreground'}">
											{#if user.is_admin}
												<ShieldCheck class="size-3" />
											{:else}
												<Shield class="size-3" />
											{/if}
											{user.is_admin ? 'Admin' : 'Member'}
										</span>
									</td>
									<td class="px-5 py-3">
										{#if user.two_factor_enabled}
											<span class="text-xs text-emerald-600">Enabled</span>
										{:else}
											<span class="text-xs text-muted-foreground">Disabled</span>
										{/if}
									</td>
									<td class="px-5 py-3 text-muted-foreground">{formatDate(user.created_at)}</td>
									<td class="px-5 py-3 text-right">
										<div class="flex items-center justify-end gap-1 flex-wrap">
											<Button variant="outline" size="xs" onclick={() => { banningUser = user; banReason = ""; banError = ""; }}>Ban</Button>
											<Button variant="outline" size="xs" disabled={unbanMut.isPending} onclick={() => unbanMut.mutate(user.id)}>Unban</Button>
											<Button variant="outline" size="xs" onclick={() => (resetUser = user)}>Force password reset</Button>
											<Button variant="outline" size="xs" onclick={() => (impersonateUser = user)}>Impersonate</Button>
											<Button variant="outline" size="xs" onclick={() => (signOutUser = user)}>Sign out everywhere</Button>
											<Button variant="outline" size="xs" onclick={() => { identityUser = user; identities = []; identitiesMut.mutate(user.id); }}>SSO identities</Button>
										<Button variant="ghost" size="sm" class="text-red-500 hover:text-red-600" onclick={() => { deletingUser = user; deleteError = ""; }}>
											<Trash2 class="size-4" />
										</Button>
										</div>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}

			{#if unbanMut.error}<p role="alert" class="text-sm text-destructive">{unbanMut.error}</p>{/if}

			<div class="flex flex-col gap-3 rounded-xl border p-4">
				<span class="text-sm font-medium">Organization</span>
				<select class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-sm outline-none w-fit" bind:value={pickedOrgId} aria-label="Organization">
					{#each orgs.data ?? [] as org (org.id)}<option value={org.id}>{org.name}</option>{/each}
				</select>
			</div>

			{#if effectiveOrgId}
				<div class="flex flex-col gap-3 rounded-xl border p-4">
					<span class="text-sm font-medium">Members of the organization</span>
					<OrgMembers orgId={effectiveOrgId} />
				</div>

				<div class="flex flex-col gap-3 rounded-xl border p-4">
					<span class="text-sm font-medium">Custom roles</span>
					<CustomRoles />
				</div>

				<div class="flex flex-col gap-3 rounded-xl border p-4">
					<span class="text-sm font-medium">Service users</span>
					<ServiceUsers orgId={effectiveOrgId} />
				</div>
			{/if}

			<TypedConfirm
				open={resetUser !== null}
				title="Force a password reset?"
				description="The user must set a new password at the next sign-in, and their sessions are revoked."
				expected={resetUser?.email ?? ""}
				confirmLabel="Force password reset"
				pending={forceResetMut.isPending}
				error={forceResetMut.error}
				onconfirm={() => resetUser && forceResetMut.mutate(resetUser.id)}
				onopenchange={(open) => { if (!open) resetUser = null; }}
			/>

			<TypedConfirm
				open={signOutUser !== null}
				title="Sign this user out everywhere?"
				description="Every session of the account ends, and so do the app access passes issued from them."
				expected={signOutUser?.email ?? ""}
				confirmLabel="Sign out everywhere"
				pending={signOutMut.isPending}
				error={signOutMut.error}
				onconfirm={() => signOutUser && signOutMut.mutate(signOutUser.id)}
				onopenchange={(open) => { if (!open) signOutUser = null; }}
			/>

			<TypedConfirm
				open={impersonateUser !== null}
				title="Impersonate this user?"
				description="You act under their account until you stop the impersonation from the banner at the top."
				expected={impersonateUser?.email ?? ""}
				confirmLabel="Impersonate"
				pending={impersonateMut.isPending}
				error={impersonateMut.error}
				onconfirm={() => impersonateUser && impersonateMut.mutate(impersonateUser.id)}
				onopenchange={(open) => { if (!open) impersonateUser = null; }}
			/>
		</div>
	</Card>
</div>