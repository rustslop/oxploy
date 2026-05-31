<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/build/show.tsx

  Build type configuration form for an application.
  Visual parity: matches Dokploy's ShowBuildChooseForm component exactly —
  same Card layout with "Build Type" header, same radio-style selection for
  build type, same conditional fields per build type (dockerfile, heroku,
  nixpacks, static, railpack), same AlertBlock about resource consumption,
  same Save button in the bottom-right, same Tailwind classes.

  Props:
    applicationId — the application to configure the build type for
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Cog from "@lucide/svelte/icons/cog";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
	import { Checkbox } from "$lib/components/ui/checkbox";
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import { useApplication } from "$lib/api/queries/applications";
	import { applicationsApi } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	/** Maps to Dokploy's BuildType enum */
	export type BuildType =
		| "dockerfile"
		| "heroku_buildpacks"
		| "paketo_buildpacks"
		| "nixpacks"
		| "static"
		| "railpack";

	const BUILD_TYPE_OPTIONS: { value: BuildType; label: string }[] = [
		{ value: "dockerfile", label: "Dockerfile" },
		{ value: "railpack", label: "Railpack" },
		{ value: "nixpacks", label: "Nixpacks" },
		{ value: "heroku_buildpacks", label: "Heroku Buildpacks" },
		{ value: "paketo_buildpacks", label: "Paketo Buildpacks" },
		{ value: "static", label: "Static" },
	];

	const RAILPACK_VERSIONS = [
		"0.15.4", "0.15.3", "0.15.2", "0.15.1", "0.15.0",
		"0.14.0", "0.13.0", "0.12.0", "0.11.0", "0.10.0",
		"0.9.2", "0.9.1", "0.9.0", "0.8.0", "0.7.0",
		"0.6.0", "0.5.0", "0.4.0", "0.3.0", "0.2.2",
	];

	export interface DeployFormProps {
		/** Application ID to configure */
		applicationId: string;
	}

	let { applicationId }: DeployFormProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let buildType = $state<BuildType>("nixpacks");
	let dockerfile = $state("");
	let dockerContextPath = $state("");
	let dockerBuildStage = $state("");
	let herokuVersion = $state("");
	let publishDirectory = $state("");
	let isStaticSpa = $state(false);
	let railpackVersion = $state("0.15.4");
	let isManualRailpackVersion = $state(false);
	let isSaving = $state(false);

	// ── Queries ──────────────────────────────────────────────────────────

	const { data, refetch } = useApplication(applicationId);

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (data) {
			// Cast to Record to access build-specific fields that may be
			// returned by the API but not in the minimal Application type
			const raw = data as unknown as Record<string, unknown>;
			buildType = (raw.build_type as BuildType) || "nixpacks";
			dockerfile = (raw.dockerfile as string) ?? "";
			dockerContextPath = (raw.docker_context_path as string) ?? "";
			dockerBuildStage = (raw.docker_build_stage as string) ?? "";
			herokuVersion = (raw.heroku_version as string) ?? "";
			publishDirectory = (raw.publish_directory as string) ?? "";
			isStaticSpa = (raw.is_static_spa as boolean) ?? false;
			railpackVersion = (raw.railpack_version as string) ?? "0.15.4";

			// Check if railpack version is manual (not in the predefined list)
			const rv = raw.railpack_version as string | undefined;
			if (rv && !RAILPACK_VERSIONS.includes(rv)) {
				isManualRailpackVersion = true;
			}
		}
	});

	// ── Derived ──────────────────────────────────────────────────────────

	let isDockerSource = $derived(data?.source_type === "docker");

	// ── Handlers ─────────────────────────────────────────────────────────

	function selectBuildType(type: BuildType) {
		buildType = type;
	}

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		isSaving = true;
		try {
			await applicationsApi.saveBuildType(applicationId, {
				build_type: buildType,
				publish_directory: buildType === "nixpacks" ? publishDirectory || null : null,
				dockerfile: buildType === "dockerfile" ? dockerfile || null : null,
				docker_context_path: buildType === "dockerfile" ? dockerContextPath || null : null,
				docker_build_stage: buildType === "dockerfile" ? dockerBuildStage || null : null,
				heroku_version: buildType === "heroku_buildpacks" ? herokuVersion || null : null,
				is_static_spa: buildType === "static" ? isStaticSpa : null,
				railpack_version: buildType === "railpack" ? railpackVersion || "0.15.4" : null,
			});
			toast.success("Build type saved");
			await refetch();
		} catch {
			toast.error("Error saving the build type");
		} finally {
			isSaving = false;
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowBuildChooseForm exactly.
  Card with bg-transparent, header "Build Type" + description + Cog icon.
  AlertBlock about resource consumption.
  Radio-style selection for build type.
  Conditional fields per build type.
  Save button at bottom-right.
-->
{#if !isDockerSource}
	<Card class="group relative w-full bg-transparent">
		<CardHeader>
			<CardTitle class="flex items-start justify-between">
				<div class="flex flex-col gap-2">
					<span class="flex flex-col space-y-0.5">Build Type</span>
					<p class="flex items-center text-sm font-normal text-muted-foreground">
						Select the way of building your code
					</p>
				</div>
				<div class="hidden space-y-1 text-sm font-normal md:block">
					<Cog class="size-6 text-muted-foreground" />
				</div>
			</CardTitle>
		</CardHeader>
		<CardContent>
			<AlertBlock>
				Builders can consume significant memory and CPU resources
				(recommended: 4+ GB RAM and 2+ CPU cores). For production
				environments, please review our
				<a
					href="https://docs.dokploy.com/docs/core/applications/going-production"
					target="_blank"
					rel="noreferrer"
					class="font-medium underline underline-offset-4"
				>
					Production Guide
				</a>
				for best practices and optimization recommendations. Builders are
				suitable for development and prototyping purposes when you have
				sufficient resources available.
			</AlertBlock>

			<form onsubmit={handleSubmit} class="grid w-full gap-4 p-2">
				<!-- Build Type Selection (radio-style, matches Dokploy exactly) -->
				<div class="space-y-3">
					<Label>Build Type</Label>
					<div class="flex flex-col space-y-1">
						{#each BUILD_TYPE_OPTIONS as option}
							<label
								class="flex items-center space-x-3 cursor-pointer"
							>
								<button
									type="button"
									role="radio"
									aria-checked={buildType === option.value}
									class="aspect-square size-4 rounded-full border border-primary text-primary shadow focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 flex items-center justify-center"
									onclick={() => selectBuildType(option.value)}
								>
									{#if buildType === option.value}
										<span class="size-2 rounded-full bg-primary"></span>
									{/if}
								</button>
								<span class="font-normal">
									{option.label}
									{#if option.value === "railpack"}
										<Badge class="ml-2 px-1 text-xs">New</Badge>
									{/if}
								</span>
							</label>
						{/each}
					</div>
				</div>

				<!-- Heroku buildpacks fields -->
				{#if buildType === "heroku_buildpacks"}
					<div class="space-y-2">
						<Label>Heroku Version (Optional)</Label>
						<Input
							placeholder="Heroku Version (Default: 24)"
							bind:value={herokuVersion}
						/>
					</div>
				{/if}

				<!-- Dockerfile fields -->
				{#if buildType === "dockerfile"}
					<div class="space-y-2">
						<Label>Docker File</Label>
						<Input
							placeholder="Path of your docker file (default: Dockerfile)"
							bind:value={dockerfile}
						/>
					</div>
					<div class="space-y-2">
						<Label>Docker Context Path</Label>
						<Input
							placeholder="Path of your docker context (default: .)"
							bind:value={dockerContextPath}
						/>
					</div>
					<div class="space-y-0.5">
						<Label>Docker Build Stage</Label>
						<p class="text-sm text-muted-foreground mb-1.5">
							Allows you to target a specific stage in a Multi-stage
							Dockerfile. If empty, Docker defaults to build the
							last defined stage.
						</p>
						<Input
							placeholder="E.g. production"
							bind:value={dockerBuildStage}
						/>
					</div>
				{/if}

				<!-- Nixpacks fields -->
				{#if buildType === "nixpacks"}
					<div class="space-y-0.5">
						<Label>Publish Directory</Label>
						<p class="text-sm text-muted-foreground mb-1.5">
							Allows you to serve a single directory via NGINX after
							the build phase. Useful if the final build assets should
							be served as a static site.
						</p>
						<Input
							placeholder="Publish Directory"
							bind:value={publishDirectory}
						/>
					</div>
				{/if}

				<!-- Static fields -->
				{#if buildType === "static"}
					<div class="flex items-center gap-x-2 p-2">
						<Checkbox
							id="checkboxIsStaticSpa"
							bind:checked={isStaticSpa}
						/>
						<Label for="checkboxIsStaticSpa">
							Single Page Application (SPA)
						</Label>
					</div>
				{/if}

				<!-- Railpack fields -->
				{#if buildType === "railpack"}
					<div class="space-y-2">
						<Label>Railpack Version</Label>
						{#if isManualRailpackVersion}
							<div class="space-y-2">
								<Input
									placeholder="Enter custom version (e.g., 0.15.4)"
									bind:value={railpackVersion}
								/>
								<Button
									type="button"
									variant="outline"
									size="sm"
									onclick={() => {
										isManualRailpackVersion = false;
										railpackVersion = "0.15.4";
									}}
								>
									Use predefined versions
								</Button>
							</div>
						{:else}
							<Select
								value={railpackVersion || "0.15.4"}
								onValueChange={(value: string) => {
									if (value === "manual") {
										isManualRailpackVersion = true;
										railpackVersion = "";
									} else {
										railpackVersion = value;
									}
								}}
							>
								<SelectTrigger>
									<SelectValue placeholder="Select Railpack version" />
								</SelectTrigger>
								<SelectContent>
									<SelectItem value="manual">
										<span class="font-medium">Manual (Custom Version)</span>
									</SelectItem>
									{#each RAILPACK_VERSIONS as version}
										<SelectItem value={version}>
											v{version}
											{#if version === "0.15.4"}
												<Badge variant="secondary" class="ml-2 px-1 text-xs">
													Latest
												</Badge>
											{/if}
										</SelectItem>
									{/each}
								</SelectContent>
							</Select>
						{/if}
						<p class="text-sm text-muted-foreground">
							Select a Railpack version or choose manual to enter a
							custom version.
							<a
								href="https://github.com/railwayapp/railpack/releases"
								target="_blank"
								rel="noreferrer"
								class="text-primary underline underline-offset-4"
							>
								View releases
							</a>
						</p>
					</div>
				{/if}

				<!-- Save button -->
				<div class="flex w-full justify-end">
					<Button type="submit" disabled={isSaving}>
						{#if isSaving}
							<Spinner size="sm" />
						{/if}
						Save
					</Button>
				</div>
			</form>
		</CardContent>
	</Card>
{/if}
