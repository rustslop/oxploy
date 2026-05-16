<script lang="ts">
	import DatabaseDetail from "./DatabaseDetail.svelte";

	let { params, location }: { params: { projectId: string; envId: string; serviceId: string }; location: { pathname: string } } = $props();
</script>

<DatabaseDetail {params} {location} />
