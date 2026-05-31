<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/general/show.tsx
  //! Also references: dokploy/apps/dokploy/components/dashboard/application/general/generic/show.tsx
  //! Also references: dokploy/apps/dokploy/components/dashboard/application/build/show.tsx

  Deploy configuration summary card showing current source, build type, and
  deploy settings in a compact read-only view.
  Visual parity: matches Dokploy's combined general/build/provider cards —
  same Card layout with header "Deploy Configuration", same grid of key-value
  rows for source type, build type, repository, branch, docker image, etc.,
  same Badge usage for status display, same text-muted-foreground styling for
  secondary labels, same Tailwind classes.

  Props:
    applicationId — the application to display config for
-->
<script lang="ts">
	import GitBranch from "@lucide/svelte/icons/git-branch";
	import Container from "@lucide/svelte/icons/container";
	import Cog from "@lucide/svelte/icons/cog";
	import Globe from "@lucide/svelte/icons/globe";
	import Server from "@lucide/svelte/icons/server";
	import ExternalLink from "@lucide/svelte/icons/external-link";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Badge } from "$lib/components/ui/badge";
	import { Separator } from "$lib/components/ui/separator";
	import { useApplication } from "$lib/api/queries/applications";

	// ── Types ────────────────────────────────────────────────────────────

	/** Human-readable labels for source types */
	const SOURCE_TYPE_LABELS: Record<string, string> = {
		github: "GitHub",
		gitlab: "GitLab",
		bitbucket: "Bitbucket",
		gitea: "Gitea",
		git: "Git",
		docker: "Docker",
		drop: "Upload",
	};

	/** Human-readable labels for build types */
	const BUILD_TYPE_LABELS: Record<string, string> = {
		dockerfile: "Dockerfile",
		heroku_buildpacks: "Heroku Buildpacks",
		paketo_buildpacks: "Paketo Buildpacks",
		nixpacks: "Nixpacks",
		static: "Static",
		railpack: "Railpack",
	};

	/** Status badge variant mapping */
	function getStatusVariant(status: string): "default" | "secondary" | "destructive" | "outline" {
		switch (status) {
			case "running":
				return "default";
			case "idle":
				return "secondary";
			case "error":
			case "cancelled":
				return "destructive";
			default:
				return "outline";
		}
	}

	export interface DeployConfigProps {
		/** Application ID to display configuration for */
		applicationId: string;
	}

	let { applicationId }: DeployConfigProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────

	const { data, isLoading } = useApplication(applicationId);

	// ── Derived ──────────────────────────────────────────────────────────

	/** Cast data to access extended fields from the full API response */
	let raw = $derived(data as Record<string, unknown> | null);

	let sourceTypeLabel = $derived(
		data?.source_type ? SOURCE_TYPE_LABELS[data.source_type] ?? data.source_type : "Not configured"
	);
	let buildTypeLabel = $derived(
		data?.build_type ? BUILD_TYPE_LABELS[data.build_type] ?? data.build_type : "Not configured"
	);
	let statusVariant = $derived(
		getStatusVariant(data?.application_status ?? "idle")
	);
	let isDockerSource = $derived(data?.source_type === "docker");
	let isGitSource = $derived(
		data?.source_type && !["docker", "drop"].includes(data.source_type)
	);

	let repoUrl = $derived(raw?.repo_url as string | null | undefined);
	let dockerImage = $derived(raw?.docker_image as string | null | undefined);
	let registryUrl = $derived(raw?.registry_url as string | null | undefined);
	let serverId = $derived(raw?.server_id as string | null | undefined);
</script>

<!--
  Visual parity: matches Dokploy's general/build/provider card layout.
  Card with "Deploy Configuration" header.
  Grid of config rows with icon + label + value.
  Separator between sections.
-->
<Card class="group relative w-full bg-transparent">
	<CardHeader>
		<CardTitle class="flex items-start justify-between">
			<div class="flex flex-col gap-2">
				<span class="flex flex-col space-y-0.5">Deploy Configuration</span>
				<p class="flex items-center text-sm font-normal text-muted-foreground">
					Current deployment settings and source configuration
				</p>
			</div>
			<div class="hidden space-y-1 text-sm font-normal md:block">
				<Cog class="size-6 text-muted-foreground" />
			</div>
		</CardTitle>
	</CardHeader>
	<CardContent>
		{#if isLoading}
			<div class="flex min-h-[10vh] items-center justify-center">
				<p class="text-sm text-muted-foreground">Loading configuration...</p>
			</div>
		{:else if data}
			<div class="grid gap-3">
				<!-- Status -->
				<div class="flex items-center justify-between py-1">
					<div class="flex items-center gap-2 text-sm">
						<Server class="size-4 text-muted-foreground" />
						<span class="text-muted-foreground">Status</span>
					</div>
					<Badge variant={statusVariant} class="capitalize">
						{data.application_status || "idle"}
					</Badge>
				</div>

				<Separator />

				<!-- Source Type -->
				<div class="flex items-center justify-between py-1">
					<div class="flex items-center gap-2 text-sm">
						<GitBranch class="size-4 text-muted-foreground" />
						<span class="text-muted-foreground">Source</span>
					</div>
					<span class="text-sm font-medium">{sourceTypeLabel}</span>
				</div>

				{#if isGitSource}
					<!-- Repository -->
					{#if repoUrl}
						<div class="flex items-center justify-between py-1">
							<div class="flex items-center gap-2 text-sm">
								<Globe class="size-4 text-muted-foreground" />
								<span class="text-muted-foreground">Repository</span>
							</div>
							<a
								href={repoUrl}
								target="_blank"
								rel="noopener noreferrer"
								class="text-sm font-medium text-primary hover:underline flex items-center gap-1"
							>
								{repoUrl}
								<ExternalLink class="size-3" />
							</a>
						</div>
					{/if}

					<!-- Branch -->
					{#if data.branch}
						<div class="flex items-center justify-between py-1">
							<div class="flex items-center gap-2 text-sm">
								<GitBranch class="size-4 text-muted-foreground" />
								<span class="text-muted-foreground">Branch</span>
							</div>
							<Badge variant="outline" class="font-mono">{data.branch}</Badge>
						</div>
					{/if}
				{/if}

				{#if isDockerSource}
					<!-- Docker Image -->
					{#if dockerImage}
						<div class="flex items-center justify-between py-1">
							<div class="flex items-center gap-2 text-sm">
								<Container class="size-4 text-muted-foreground" />
								<span class="text-muted-foreground">Docker Image</span>
							</div>
							<Badge variant="outline" class="font-mono">{dockerImage}</Badge>
						</div>
					{/if}

					<!-- Registry URL -->
					{#if registryUrl}
						<div class="flex items-center justify-between py-1">
							<div class="flex items-center gap-2 text-sm">
								<Globe class="size-4 text-muted-foreground" />
								<span class="text-muted-foreground">Registry</span>
							</div>
							<span class="text-sm font-medium">{registryUrl}</span>
						</div>
					{/if}
				{/if}

				<Separator />

				<!-- Build Type -->
				<div class="flex items-center justify-between py-1">
					<div class="flex items-center gap-2 text-sm">
						<Cog class="size-4 text-muted-foreground" />
						<span class="text-muted-foreground">Build Type</span>
					</div>
					<span class="text-sm font-medium">{buildTypeLabel}</span>
				</div>

				<!-- Server -->
				{#if serverId}
					<div class="flex items-center justify-between py-1">
						<div class="flex items-center gap-2 text-sm">
							<Server class="size-4 text-muted-foreground" />
							<span class="text-muted-foreground">Server</span>
						</div>
						<span class="text-sm font-medium">{serverId}</span>
					</div>
				{/if}
			</div>
		{:else}
			<div class="flex min-h-[10vh] items-center justify-center">
				<p class="text-sm text-muted-foreground">No configuration data available</p>
			</div>
		{/if}
	</CardContent>
</Card>
