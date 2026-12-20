<script lang="ts">
	import { push } from "svelte-spa-router";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { ArrowLeft, Hammer, Pencil, Play, Plus, ScrollText, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import NumberTile from "$lib/components/shared/NumberTile.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";
	import {
		BUILD_TYPES,
		buildersApi,
		buildsApi,
		registryApi,
		serversApi,
		sshKeysApi,
		type Build,
		type BuildMonthlyStats,
		type BuildSourceType,
		type BuildSpec,
		type BuildType,
		type BuildVersion,
		type TagRules,
	} from "$lib/api/client";

	// A build is a resource of its own (BLD-019): a source, a builder, tag rules and a registry.
	// A run of it builds one version and pushes every tag of it; an application follows it by its
	// `buildId`. The form carries the source, the builder, the tags and where the image goes.
	type Values = {
		name: string;
		description: string;
		build_type: BuildType;
		source_type: BuildSourceType;
		repository: string;
		branch: string;
		build_path: string;
		dockerfile: string;
		dockerfile_content: string;
		build_args: string;
		build_secrets: string;
		env: string;
		ssh_key_id: string;
		docker_build_stage: string;
		docker_context_path: string;
		clean_cache: boolean;
		is_debug_enabled: boolean;
		create_env_file: boolean;
		include_source_commit_in_build: boolean;
		inject_build_args_to_dockerfile: boolean;
		railpack_version: string;
		heroku_version: string;
		install_command: string;
		build_command: string;
		start_command: string;
		static_image: string;
		custom_nginx_configuration: string;
		publish_directory: string;
		is_static_spa: boolean;
		shallow_clone: boolean;
		lfs: boolean;
		submodules: boolean;
		build_server_id: string;
		builder_id: string;
		registry_id: string;
		image_name: string;
		platforms: string[];
		version_major: number | null;
		version_minor: number | null;
		version_patch: number | null;
		auto_increment: boolean;
		include_version_tags: boolean;
		include_latest_tag: boolean;
		include_commit_tag: boolean;
		image_tag: string;
	};

	const empty: Values = {
		name: "",
		description: "",
		build_type: "dockerfile",
		source_type: "git",
		repository: "",
		branch: "",
		build_path: "",
		dockerfile: "",
		dockerfile_content: "",
		build_args: "",
		build_secrets: "",
		env: "",
		ssh_key_id: "",
		docker_build_stage: "",
		docker_context_path: "",
		clean_cache: false,
		is_debug_enabled: false,
		create_env_file: false,
		include_source_commit_in_build: false,
		inject_build_args_to_dockerfile: true,
		railpack_version: "",
		heroku_version: "",
		install_command: "",
		build_command: "",
		start_command: "",
		static_image: "",
		custom_nginx_configuration: "",
		publish_directory: "",
		is_static_spa: false,
		shallow_clone: true,
		lfs: false,
		submodules: false,
		build_server_id: "",
		builder_id: "",
		registry_id: "",
		image_name: "",
		platforms: [],
		version_major: 0,
		version_minor: 0,
		version_patch: 0,
		auto_increment: true,
		include_version_tags: true,
		include_latest_tag: true,
		include_commit_tag: true,
		image_tag: "",
	};

	const builderOptions = BUILD_TYPES.map((builder) => ({ value: builder.value, label: builder.label }));

	const fields: Field<Values>[] = [
		{
			kind: "text",
			name: "name",
			label: "Name",
			required: true,
			placeholder: "my-app",
			help: "It names the image where no image name is set: lowercase letters, digits and . _ - as my-app or team/my-app.",
		},
		{ kind: "text", name: "description", label: "Description" },
		{ kind: "select", name: "build_type", label: "Builder", options: builderOptions },
		{
			kind: "select",
			name: "source_type",
			label: "Source",
			options: [
				{ value: "git", label: "A Git repository, cloned for each run" },
				{ value: "dockerfile", label: "A Dockerfile written here" },
			],
		},
		{ kind: "text", name: "repository", label: "Repository", placeholder: "https://host/team/app or git@host:team/app" },
		{ kind: "text", name: "branch", label: "Branch", placeholder: "The repository's default" },
		{ kind: "text", name: "build_path", label: "Build path", placeholder: "A directory inside the repository" },
		{ kind: "text", name: "dockerfile", label: "Dockerfile", placeholder: "Dockerfile, relative to the build path" },
		{ kind: "code", name: "dockerfile_content", label: "Dockerfile", placeholder: "FROM …" },
		{
			kind: "code",
			name: "build_args",
			label: "Build arguments",
			placeholder: '[["NODE_ENV", "production"]]',
			help: "A JSON list of a name and a value for each.",
		},
		{
			kind: "code",
			name: "build_secrets",
			label: "Build secrets",
			placeholder: '[["NPM_TOKEN", "…"]]',
			help: "A JSON list of a name and a value for each.",
		},
		{ kind: "code", name: "env", label: "Environment of the build", placeholder: "KEY=value" },
		{
			kind: "select",
			name: "ssh_key_id",
			label: "SSH key",
			options: [],
			placeholder: "None",
			help: "The key a private repository is cloned with.",
		},
		{ kind: "text", name: "docker_build_stage", label: "Docker build stage", placeholder: "The last stage of the Dockerfile" },
		{ kind: "text", name: "docker_context_path", label: "Docker context path", placeholder: "The root of the repository" },
		{ kind: "text", name: "install_command", label: "Install command", placeholder: "As Nixpacks and Railpack find it" },
		{ kind: "text", name: "build_command", label: "Build command", placeholder: "As Nixpacks and Railpack find it" },
		{ kind: "text", name: "start_command", label: "Start command", placeholder: "As Nixpacks and Railpack find it" },
		{ kind: "text", name: "railpack_version", label: "Railpack version", placeholder: "The builder's default" },
		{ kind: "text", name: "heroku_version", label: "Heroku builder version", placeholder: "The builder's default" },
		{ kind: "text", name: "static_image", label: "Server image of a static build", placeholder: "The default static image" },
		{ kind: "text", name: "publish_directory", label: "Directory a static build serves", placeholder: "dist" },
		{ kind: "toggle", name: "is_static_spa", label: "A static build is a single-page application" },
		{ kind: "code", name: "custom_nginx_configuration", label: "nginx configuration of a static build" },
		{ kind: "toggle", name: "clean_cache", label: "Build with no cache" },
		{ kind: "toggle", name: "is_debug_enabled", label: "Verbose builder output" },
		{ kind: "toggle", name: "create_env_file", label: "Write a .env file into the build context" },
		{ kind: "toggle", name: "include_source_commit_in_build", label: "Pass the commit built as SOURCE_COMMIT" },
		{ kind: "toggle", name: "inject_build_args_to_dockerfile", label: "Add an ARG line per build argument after each FROM" },
		{ kind: "toggle", name: "shallow_clone", label: "Clone only the newest commit" },
		{ kind: "toggle", name: "lfs", label: "Replace Git LFS pointers with their files" },
		{ kind: "toggle", name: "submodules", label: "Clone with submodules" },
	];
	const placeFields: Field<Values>[] = [
		{ kind: "select", name: "build_server_id", label: "Build server", options: [], placeholder: "The server Oxploy runs on" },
		{
			kind: "select",
			name: "builder_id",
			label: "Or a builder",
			options: [],
			placeholder: "None",
			help: "A server builder or a cloud builder, instead of a build server. An AWS builder needs a registry.",
		},
		{ kind: "select", name: "registry_id", label: "Registry", options: [], placeholder: "Left on the server that built it" },
		{ kind: "text", name: "image_name", label: "Image name", placeholder: "The build's name" },
		{
			kind: "list",
			name: "platforms",
			label: "Platforms",
			placeholder: "linux/amd64",
			help: "One os/arch a line; none is the platform of the server that builds. Several need a registry, and the dockerfile, static or railpack builder.",
		},
	];
	const tagFields: Field<Values>[] = [
		{ kind: "number", name: "version_major", label: "Version: major", min: 0 },
		{ kind: "number", name: "version_minor", label: "Version: minor", min: 0 },
		{ kind: "number", name: "version_patch", label: "Version: patch", min: 0 },
		{ kind: "toggle", name: "auto_increment", label: "Add one to the patch version at each run" },
		{ kind: "toggle", name: "include_version_tags", label: "Also push the 1.2 and 1 tags of the version" },
		{ kind: "toggle", name: "include_latest_tag", label: "Also push latest" },
		{ kind: "toggle", name: "include_commit_tag", label: "Also push the short hash of the commit built" },
		{ kind: "text", name: "image_tag", label: "Tag postfix", placeholder: "aarch64 gives 1.2.3-aarch64" },
	];
	// The name and the environment stay: an application follows the build by them.
	const editFields: Field<Values>[] = fields.filter((field) => field.name !== "name").concat(placeFields, tagFields);

	const columns: Column<Build>[] = [
		{ label: "Name", value: (build) => build.name, class: "font-medium", icon: () => Hammer },
		{ label: "Builder", value: (build) => `${BUILD_TYPES.find((entry) => entry.value === build.config.buildType)?.label ?? build.config.buildType}, ${build.config.sourceType}` },
		{ label: "Platforms", value: (build) => build.platforms.join(", ") },
		{ label: "Version", value: (build) => build.latestVersion },
		{ label: "Image", value: (build) => build.latestImage, class: "font-mono text-xs" },
		{ label: "Updated", value: (build) => when(build.updatedAt) },
	];

	type VersionRow = BuildVersion & { id: string };

	const versionColumns: Column<VersionRow>[] = [
		{ label: "Version", value: (version) => version.version, class: "font-medium" },
		{ label: "Image", value: (version) => version.image, class: "font-mono text-xs" },
		{ label: "Tags", value: (version) => version.tags.join(", "), class: "font-mono text-xs" },
		{ label: "Commit", value: (version) => version.commit },
		{ label: "Duration", value: (version) => `${Math.round(version.duration_ms / 1000)} s` },
		{ label: "Finished", value: (version) => (version.finished_at ? when(version.finished_at) : "") },
	];

	let { params }: { params: { projectId: string; envId: string } } = $props();
	const projectId = $derived(params.projectId);
	const envId = $derived(params.envId);

	const builds = useQuery(() => buildsApi.listByEnv(envId));
	// What the form offers a choice of: servers, builders and registries.
	const servers = useQuery(() => serversApi.list());
	const builders = useQuery(() => buildersApi.list());
	const registries = useQuery(() => registryApi.list());
	const keys = useQuery(() => sshKeysApi.list());

	/** The fields of the form as they are now, with the places a build may name and push to. */
	const withPlaces = $derived(
		[...fields, ...placeFields, ...tagFields].map((field): Field<Values> => {
			if (field.kind !== "select") return field;
			if (field.name === "build_server_id") {
				return { ...field, options: (servers.data ?? []).map((server) => ({ value: server.id, label: server.name })) };
			}
			if (field.name === "builder_id") {
				return { ...field, options: (builders.data ?? []).map((builder) => ({ value: builder.id, label: builder.name })) };
			}
			if (field.name === "registry_id") {
				return {
					...field,
					options: (registries.data ?? []).map((registry) => ({ value: registry.id, label: registry.registry_name })),
				};
			}
			if (field.name === "ssh_key_id") {
				return { ...field, options: (keys.data ?? []).map((key) => ({ value: key.id, label: key.name })) };
			}
			return field;
		}),
	);
	const editWithPlaces = $derived(editFields.map((field) => withPlaces.find((other) => other.name === field.name) ?? field));

	let showCreate = $state(false);
	let values = $state<Values>({ ...empty });
	let editing = $state<Build | null>(null);
	let chosen = $state<Build | null>(null);
	let deleting = $state<Build | null>(null);
	let log = $state<{ version: string; text: string } | null>(null);
	let queued = $state<string | null>(null);

	/** The spec as a write sends it: what the form holds over what the build kept. */
	function spec(typed: Values, kept: Partial<BuildSpec> = {}): BuildSpec {
		const text = (value: string) => value.trim() || null;
		return {
			...kept,
			buildType: typed.build_type,
			sourceType: typed.source_type,
			repository: text(typed.repository),
			branch: text(typed.branch),
			buildPath: text(typed.build_path),
			dockerfile: text(typed.dockerfile),
			dockerfileContent: text(typed.dockerfile_content),
			buildArgs: text(typed.build_args),
			buildSecrets: text(typed.build_secrets),
			env: text(typed.env),
			sshKeyId: text(typed.ssh_key_id),
			dockerBuildStage: text(typed.docker_build_stage),
			dockerContextPath: text(typed.docker_context_path),
			cleanCache: typed.clean_cache,
			isDebugEnabled: typed.is_debug_enabled,
			createEnvFile: typed.create_env_file,
			includeSourceCommitInBuild: typed.include_source_commit_in_build,
			injectBuildArgsToDockerfile: typed.inject_build_args_to_dockerfile,
			railpackVersion: text(typed.railpack_version),
			herokuVersion: text(typed.heroku_version),
			installCommand: text(typed.install_command),
			buildCommand: text(typed.build_command),
			startCommand: text(typed.start_command),
			staticImage: text(typed.static_image),
			customNginxConfiguration: text(typed.custom_nginx_configuration),
			publishDirectory: text(typed.publish_directory),
			isStaticSpa: typed.is_static_spa,
			shallowClone: typed.shallow_clone,
			lfs: typed.lfs,
			submodules: typed.submodules,
		} as BuildSpec;
	}

	function rules(typed: Values): TagRules {
		return {
			versionMajor: typed.version_major ?? 0,
			versionMinor: typed.version_minor ?? 0,
			versionPatch: typed.version_patch ?? 0,
			autoIncrement: typed.auto_increment,
			includeVersionTags: typed.include_version_tags,
			includeLatestTag: typed.include_latest_tag,
			includeCommitTag: typed.include_commit_tag,
			imageTag: typed.image_tag.trim() || null,
		};
	}

	function read(build: Build): Values {
		return {
			...empty,
			name: build.name,
			description: build.description ?? "",
			build_type: build.config.buildType ?? "dockerfile",
			source_type: build.config.sourceType ?? "git",
			repository: build.config.repository ?? "",
			branch: build.config.branch ?? "",
			build_path: build.config.buildPath ?? "",
			dockerfile: build.config.dockerfile ?? "",
			dockerfile_content: build.config.dockerfileContent ?? "",
			build_args: build.config.buildArgs ?? "",
			build_secrets: build.config.buildSecrets ?? "",
			env: build.config.env ?? "",
			ssh_key_id: build.config.sshKeyId ?? "",
			docker_build_stage: build.config.dockerBuildStage ?? "",
			docker_context_path: build.config.dockerContextPath ?? "",
			clean_cache: build.config.cleanCache ?? false,
			is_debug_enabled: build.config.isDebugEnabled ?? false,
			create_env_file: build.config.createEnvFile ?? false,
			include_source_commit_in_build: build.config.includeSourceCommitInBuild ?? false,
			inject_build_args_to_dockerfile: build.config.injectBuildArgsToDockerfile ?? false,
			railpack_version: build.config.railpackVersion ?? "",
			heroku_version: build.config.herokuVersion ?? "",
			install_command: build.config.installCommand ?? "",
			build_command: build.config.buildCommand ?? "",
			start_command: build.config.startCommand ?? "",
			static_image: build.config.staticImage ?? "",
			custom_nginx_configuration: build.config.customNginxConfiguration ?? "",
			publish_directory: build.config.publishDirectory ?? "",
			is_static_spa: build.config.isStaticSpa ?? false,
			shallow_clone: build.config.shallowClone ?? false,
			lfs: build.config.lfs ?? false,
			submodules: build.config.submodules ?? false,
			build_server_id: build.buildServerId ?? "",
			builder_id: build.builderId ?? "",
			registry_id: build.registryId ?? "",
			image_name: build.imageName ?? "",
			platforms: [...build.platforms],
			version_major: build.tagRules.versionMajor ?? 0,
			version_minor: build.tagRules.versionMinor ?? 0,
			version_patch: build.tagRules.versionPatch ?? 0,
			auto_increment: build.tagRules.autoIncrement ?? false,
			include_version_tags: build.tagRules.includeVersionTags ?? false,
			include_latest_tag: build.tagRules.includeLatestTag ?? false,
			include_commit_tag: build.tagRules.includeCommitTag ?? false,
			image_tag: build.tagRules.imageTag ?? "",
		};
	}

	/**
	 * The reasons of the API by field. A fault on a field the API does not name, as the
	 * repository or a version part, comes under `build`: each goes to the field its text names.
	 */
	function byField(errors: Record<string, string[]>): Record<string, string[]> {
		const out: Record<string, string[]> = {};
		for (const [name, reasons] of Object.entries(errors)) {
			if (name !== "build") {
				out[name] = reasons;
				continue;
			}
			for (const reason of reasons) {
				const field = (Object.keys(empty) as (keyof Values)[]).find(
					(key) => reason.startsWith(key) && [":", " "].includes(reason[key.length] ?? ""),
				);
				(field ? (out[field] ??= []) : (out.build ??= [])).push(reason);
			}
		}
		return out;
	}

	/** Why a write was refused: the reasons under a field the form does not show, else its message. */
	function refused(errors: Record<string, string[]>, shown: Field<Values>[], message: string | null): string | null {
		const mapped = byField(errors);
		const rest = Object.entries(mapped)
			.filter(([name]) => !shown.some((field) => field.name === name))
			.map(([, reasons]) => reasons.join(" "))
			.join(" ");
		return rest || message;
	}

	const createMut = useMutation(
		() =>
			buildsApi.create({
				name: values.name.trim(),
				description: values.description.trim() || undefined,
				environmentId: envId,
				buildServerId: values.build_server_id || null,
				builderId: values.builder_id || null,
				registryId: values.registry_id || null,
				imageName: values.image_name.trim() || null,
				config: spec(values),
				platforms: values.platforms,
				tagRules: rules(values),
			}),
		{
			onSuccess: () => {
				builds.refetch();
				values = { ...empty };
			},
		},
	);

	const runMut = useMutation(
		(build: Build) => buildsApi.run(build.id),
		{
			onSuccess: (result, build) => {
				queued = result.job_id;
				open(build);
			},
		},
	);

	const deleteMut = useMutation(
		(build: Build) => buildsApi.delete(build.id),
		{
			onSuccess: (_: void, build: Build) => {
				deleting = null;
				if (editing?.id === build.id) editing = null;
				builds.refetch();
			},
		},
	);

	// The versions and the runs of the month of the build picked in the table.
	const versions = useQuery(async () => (chosen ? buildsApi.versions(chosen.id) : []));
	const stats = useQuery(async (): Promise<BuildMonthlyStats | null> => (chosen ? buildsApi.stats(chosen.id) : null));
	function open(build: Build) {
		chosen = build;
		log = null;
		versions.refetch();
		stats.refetch();
	}

	async function showLog(version: VersionRow) {
		if (!chosen) return;
		try {
			log = { version: version.version, text: (await buildsApi.runLogs(chosen.id, version.job_id)).logs };
		} catch (e: unknown) {
			log = { version: version.version, text: e instanceof Error ? e.message : String(e) };
		}
	}

	function when(iso: string): string {
		const date = new Date(iso);
		return Number.isNaN(date.getTime())
			? iso
			: date.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
	}

	function seconds(ms: number | null): string {
		return ms === null ? "" : ms < 60_000 ? `${Math.round(ms / 1000)} s` : `${Math.round(ms / 60_000)} min`;
	}
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-wrap items-center justify-between gap-3">
		<div class="flex items-center gap-3">
			<Button variant="ghost" size="icon" onclick={() => push(`/dashboard/project/${projectId}/environment/${envId}`)}>
				<ArrowLeft class="size-4" />
			</Button>
			<div>
				<h1 class="text-2xl font-bold tracking-tight">Builds</h1>
				<p class="text-sm text-muted-foreground">
					Each run of a build makes a new version of its image. An application follows a build by picking it as the build it deploys.
				</p>
			</div>
		</div>
		<Button
			onclick={() => {
				showCreate = !showCreate;
				editing = null;
			}}
		>
			<Plus class="size-4" />
			Create Build
		</Button>
	</div>

	{#if showCreate}
		<section class="flex flex-col gap-3 rounded-lg border p-4 max-w-2xl" aria-label="Create a build">
			<ResourceForm
				fields={withPlaces}
				bind:values
				title="Create Build"
				description="The first run starts from the version below and pushes every tag switched on."
				submitLabel="Create"
				pendingLabel="Creating…"
				pending={createMut.isPending}
				error={refused(createMut.fields, withPlaces, createMut.error)}
				fieldErrors={byField(createMut.fields)}
				onsubmit={() => createMut.mutate()}
				oncancel={() => (showCreate = false)}
			/>
		</section>
	{/if}

	{#if editing}
		{@const build = editing}
		<section class="flex flex-col gap-3 rounded-lg border p-4 max-w-xl" aria-label="Change a build">
			<SettingsForm
				fields={editWithPlaces}
				resource={build}
				title="Edit {build.name}"
				read={read}
				write={(typed) =>
					buildsApi.update(build.id, {
						description: typed.description.trim(),
						buildServerId: typed.build_server_id,
						builderId: typed.builder_id,
						registryId: typed.registry_id,
						imageName: typed.image_name.trim(),
						config: spec(typed, build.config),
						platforms: typed.platforms,
						tagRules: rules(typed),
					})}
				onSaved={(stored) => {
					editing = stored;
					if (chosen?.id === stored.id) chosen = stored;
					builds.refetch();
				}}
			/>
			<div>
				<Button variant="outline" onclick={() => (editing = null)}>Done</Button>
			</div>
		</section>
	{/if}

	<ResourceTable
		{columns}
		rows={builds.data}
		loading={builds.isLoading}
		error={builds.error}
		emptyText="No build in this environment yet."
		onRetry={() => builds.refetch()}
	>
		{#snippet actions(build)}
			<Button
				variant="outline"
				size="sm"
				disabled={runMut.isPending}
				aria-label="Run {build.name}"
				title="Run: build the next version and push it"
				onclick={() => {
					queued = null;
					runMut.mutate(build);
				}}
			>
				<Play class="size-4" />
			</Button>
			<Button variant="ghost" size="sm" aria-label="Versions of {build.name}" title="Versions and runs" onclick={() => open(build)}>
				<ScrollText class="size-4" />
			</Button>
			<Button variant="ghost" size="sm" aria-label="Edit {build.name}" title="Edit" onclick={() => { editing = build; showCreate = false; }}>
				<Pencil class="size-4" />
			</Button>
			<Button variant="ghost" size="sm" aria-label="Delete {build.name}" title="Delete" onclick={() => (deleting = build)}>
				<Trash2 class="size-4 text-destructive" />
			</Button>
		{/snippet}
	</ResourceTable>

	{#if runMut.isError}
		<p role="alert" class="text-sm text-destructive">{runMut.error}</p>
	{:else if runMut.isSuccess}
		<p role="status" class="text-sm text-emerald-600">Run queued as job {queued}. Its version appears below once it ends: refresh to read it.</p>
	{/if}

	{#if chosen}
		{@const build = chosen}
		<section class="flex flex-col gap-4" aria-label="Versions of {build.name}">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<h2 class="text-sm font-semibold">Versions of {build.name}</h2>
				<Button variant="outline" size="sm" onclick={() => { versions.refetch(); stats.refetch(); }}>Refresh</Button>
			</div>
			<div class="grid gap-3 sm:grid-cols-4">
				<NumberTile label="Builds" value={stats.data?.builds} detail={stats.data?.month} />
				<NumberTile label="Failed" value={stats.data?.build_errors} />
				<NumberTile label="Build time" value={stats.data ? seconds(stats.data.build_ms) : null} detail="The runs of the month together" />
				<NumberTile label="Last run" value={stats.data ? seconds(stats.data.last_run_ms ?? null) : null} detail={stats.data?.last_run_at ? when(stats.data.last_run_at) : null} />
			</div>
			{#if stats.error}
				<p role="alert" class="text-sm text-destructive">{stats.error}</p>
			{/if}
			<ResourceTable
				columns={versionColumns}
				rows={(versions.data ?? []).map((version) => ({ ...version, id: version.job_id }))}
				loading={versions.isLoading}
				error={versions.error}
				emptyText="No run has produced a version yet."
				onRetry={() => versions.refetch()}
			>
				{#snippet actions(version)}
					<Button variant="ghost" size="sm" aria-label="Log of version {version.version}" title="Log" onclick={() => showLog(version)}>
						<ScrollText class="size-4" />
					</Button>
				{/snippet}
			</ResourceTable>
			{#if log}
				<h3 class="text-sm font-medium">Log of version {log.version}</h3>
				<pre class="max-h-80 overflow-auto rounded-lg border bg-muted/30 p-3 font-mono text-xs whitespace-pre-wrap">{log.text || "The log is empty."}</pre>
			{/if}
		</section>
	{/if}
</div>

<TypedConfirm
	open={deleting !== null}
	title="Delete {deleting?.name ?? "build"}?"
	description="The build is forgotten. The images its runs pushed stay in their registry. A build with a run waiting or running, or one an application follows, is refused."
	expected={deleting?.name ?? ""}
	confirmLabel="Delete"
	pending={deleteMut.isPending}
	error={deleteMut.error}
	onconfirm={() => deleting && deleteMut.mutate(deleting)}
	onopenchange={(open) => {
		if (!open) {
			deleting = null;
			deleteMut.reset();
		}
	}}
/>
