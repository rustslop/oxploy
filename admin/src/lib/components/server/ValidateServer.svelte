<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/validate-server.tsx
  //!
  //! Server validation panel showing Docker, Swarm, network, and directory status checks.
  //! Displays each check as a StatusRow with pass/fail indicators.
  //!
  //! Visual parity: matches Dokploy's ValidateServer exactly:
  //!   - Card with bg-background, CardHeader with PcCase icon + title + RefreshCw button
  //!   - Loading state: Loader2 + "Checking Server configuration" text
  //!   - Border rounded-lg p-4 container for status rows
  //!   - Same "text-lg font-semibold mb-1" heading, "text-sm text-muted-foreground mb-4" description
  //!   - Grid gap-2.5 for status rows
  //!   - AlertBlock for error display
-->
<script lang="ts">
	import { PcCase, RefreshCw, Loader2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import StatusRow from "./StatusRow.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { apiFetch } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	/** Server validation check result from the API */
	export interface ValidationResult {
		docker: {
			enabled: boolean;
			version?: string;
		};
		rclone: {
			enabled: boolean;
			version?: string;
		};
		nixpacks: {
			enabled: boolean;
			version?: string;
		};
		buildpacks: {
			enabled: boolean;
			version?: string;
		};
		railpack: {
			enabled: boolean;
			version?: string;
		};
		isSwarmInstalled: boolean;
		isDokployNetworkInstalled: boolean;
		isMainDirectoryInstalled: boolean;
		privilegeMode?: "root" | "sudo" | "none";
		dockerGroupMember?: boolean;
	}

	export interface ValidateServerProps {
		/** Server ID to validate */
		serverId: string;
		/** Whether this is a build server (hides some checks) */
		isBuildServer?: boolean;
	}

	let {
		serverId,
		isBuildServer = false,
	}: ValidateServerProps = $props();

	// ── State ────────────────────────────────────────────────────────────
	let isRefreshing = $state(false);

	// ── Queries ──────────────────────────────────────────────────────────
	const validationQuery = useQuery<ValidationResult>(
		() => apiFetch(`/servers/${serverId}/validate`),
	);

	// ── Derived ──────────────────────────────────────────────────────────
	let data = $derived(validationQuery.data);
	let isPending = $derived(validationQuery.isLoading);
	let isError = $derived(!!validationQuery.error);
	let errorMsg = $derived(validationQuery.error);

	// ── Handlers ─────────────────────────────────────────────────────────
	async function handleRefresh() {
		isRefreshing = true;
		await validationQuery.refetch();
		isRefreshing = false;
	}
</script>

<!--
  Visual parity: matches Dokploy's ValidateServer layout exactly.
  Same Card with bg-background, same CardHeader layout with icon + title + button,
  same border rounded-lg p-4 status container, same grid gap-2.5 for StatusRows.
-->
<CardContent class="p-0">
	<div class="flex flex-col gap-4">
		<Card class="bg-background">
			<CardHeader class="flex flex-row items-center justify-between flex-wrap gap-2">
				<div class="flex flex-row gap-2 justify-between w-full max-sm:flex-col">
					<div class="flex flex-col gap-1">
						<div class="flex items-center gap-2">
							<PcCase class="size-5" />
							<CardTitle class="text-xl">Setup Validation</CardTitle>
						</div>
						<CardDescription>
							Check if your server is ready for deployment
						</CardDescription>
					</div>
					<Button
						onclick={handleRefresh}
						disabled={isRefreshing || isPending}
					>
						{#if isRefreshing}
							<Loader2 class="size-4 animate-spin" />
						{:else}
							<RefreshCw class="size-4" />
						{/if}
						Refresh
					</Button>
				</div>
				{#if isError}
					<div class="flex items-center gap-2 w-full">
						<AlertBlock type="error" class="w-full">
							{errorMsg || "Failed to validate server"}
						</AlertBlock>
					</div>
				{/if}
			</CardHeader>

			<CardContent class="flex flex-col gap-4">
				{#if isPending}
					<div class="flex items-center justify-center text-muted-foreground py-4">
						<Loader2 class="mr-2 h-4 w-4 animate-spin" />
						<span>Checking Server configuration</span>
					</div>
				{:else if data}
					<div class="grid w-full gap-4">
						<div class="border rounded-lg p-4">
							<h3 class="text-lg font-semibold mb-1">Status</h3>
							<p class="text-sm text-muted-foreground mb-4">
								{isBuildServer
									? "Shows the build server configuration status"
									: "Shows the server configuration status"}
							</p>
							<div class="grid gap-2.5">
								<StatusRow
									label="Docker Installed"
									isEnabled={data.docker?.enabled}
									description={data.docker?.enabled ? `Installed: ${data.docker.version}` : undefined}
								/>
								{#if !isBuildServer}
									<StatusRow
										label="RClone Installed"
										isEnabled={data.rclone?.enabled}
										description={data.rclone?.enabled ? `Installed: ${data.rclone.version}` : undefined}
									/>
								{/if}
								<StatusRow
									label="Nixpacks Installed"
									isEnabled={data.nixpacks?.enabled}
									description={data.nixpacks?.enabled ? `Installed: ${data.nixpacks.version}` : undefined}
								/>
								<StatusRow
									label="Buildpacks Installed"
									isEnabled={data.buildpacks?.enabled}
									description={data.buildpacks?.enabled ? `Installed: ${data.buildpacks.version}` : undefined}
								/>
								<StatusRow
									label="Railpack Installed"
									isEnabled={data.railpack?.enabled}
									description={data.railpack?.enabled ? `Installed: ${data.railpack.version}` : undefined}
								/>
								{#if !isBuildServer}
									<StatusRow
										label="Docker Swarm Initialized"
										isEnabled={data.isSwarmInstalled}
										description={data.isSwarmInstalled ? "Initialized" : "Not Initialized"}
									/>
									<StatusRow
										label="Oxploy Network Created"
										isEnabled={data.isDokployNetworkInstalled}
										description={data.isDokployNetworkInstalled ? "Created" : "Not Created"}
									/>
								{/if}
								<StatusRow
									label="Main Directory Created"
									isEnabled={data.isMainDirectoryInstalled}
									description={data.isMainDirectoryInstalled ? "Created" : "Not Created"}
								/>
								<StatusRow
									label="Privilege Mode"
									isEnabled={data.privilegeMode === "root" || data.privilegeMode === "sudo"}
									description={
										data.privilegeMode === "root"
											? "Running as root"
											: data.privilegeMode === "sudo"
												? "Running with sudo"
												: "No sudo access (required for non-root)"
									}
								/>
								<StatusRow
									label="Docker Group"
									isEnabled={data.dockerGroupMember}
									description={data.dockerGroupMember ? "User is in docker group" : "User is not in docker group"}
								/>
							</div>
						</div>
					</div>
				{/if}
			</CardContent>
		</Card>
	</div>
</CardContent>
