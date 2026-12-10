<script lang="ts">
	import type { Field } from "$lib/components/shared/ResourceForm.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import { composeApi, type Compose } from "$lib/api/client";

	// How a deploy of the compose reads its files and what it starts (CMP-017, CMP-018): the
	// files applied after the compose file, in order, and whether a deploy where nothing changed
	// starts nothing. Saved with one request.
	type Values = { compose_files: string[]; only_if_changed: boolean; build_command: string; raw_mode: boolean };

	const fields: Field<Values>[] = [
		{
			kind: "list",
			name: "compose_files",
			label: "Compose files after the compose file",
			placeholder: "compose.override.yml",
			help: "One path a line, in the order they are applied, as docker compose -f a -f b reads them. Each is relative to the compose's code directory.",
		},
		{
			kind: "toggle",
			name: "only_if_changed",
			label: "Start nothing where no service changed",
			help: "A deploy compares each service with the last deploy: what did not change is left as it runs, and only what changed starts again. The first deploy after this is switched on is a full one.",
		},
		{
			kind: "text",
			name: "build_command",
			label: "Build command",
			placeholder: "docker compose build",
			help: "The compose command that builds the images before the stack starts; empty when the start command builds.",
		},
		{
			kind: "toggle",
			name: "raw_mode",
			label: "Deploy the compose file exactly as given",
			help: "No domain labels, no networks and no suffix are added.",
		},
	];

	let { compose, onSaved }: { compose: Compose; onSaved?: (compose: Compose) => void } = $props();
</script>

<SettingsForm
	fields={fields}
	resource={compose}
	title="Deploy options"
	description="A deploy of this compose reads these files and starts what changed."
	read={(stored) => ({
			compose_files: [...stored.compose_files],
			only_if_changed: stored.only_if_changed,
			build_command: stored.build_command,
			raw_mode: stored.raw_mode,
		})}
	write={(typed) =>
		// The switch is sent only when it changed: turning it on makes the next deploy a full one.
		composeApi.update(compose.id, {
			compose_files: typed.compose_files,
			build_command: typed.build_command.trim(),
			...(typed.only_if_changed === compose.only_if_changed ? {} : { only_if_changed: typed.only_if_changed }),
			...(typed.raw_mode === compose.raw_mode ? {} : { raw_mode: typed.raw_mode }),
		})
	}
	{onSaved}
/>
