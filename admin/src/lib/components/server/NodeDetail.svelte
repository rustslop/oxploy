<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/cluster/nodes/show-node-data.tsx
  //!
  //! Node detail dialog showing the full JSON config of a swarm node.
  //! Used as a dropdown menu item inside the nodes table to view
  //! raw node metadata.
  //!
  //! Visual parity: matches Dokploy's ShowNodeData exactly:
  //!   - Dialog with sm:max-w-5xl
  //!   - DropdownMenuItem trigger with "View Config" label
  //!   - JSON code block in rounded-lg border p-4 bg-card
  //!   - whitespace-pre-wrap break-words formatting
-->
<script lang="ts">
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import { DropdownMenuItem } from "$lib/components/ui/dropdown-menu";

	// ── Types ────────────────────────────────────────────────────────────

	export interface NodeDetailProps {
		/** The raw node data to display (full Docker node object) */
		data: unknown;
	}

	let { data }: NodeDetailProps = $props();
</script>

<!--
  Visual parity: matches Dokploy's ShowNodeData exactly.
  Dialog with sm:max-w-5xl, JSON code block with
  whitespace-pre-wrap break-words inside rounded-lg border p-4 bg-card.
-->
<Dialog>
	<DialogTrigger>
		<DropdownMenuItem
			class="w-full cursor-pointer"
			onSelect={(e: Event) => e.preventDefault()}
		>
			View Config
		</DropdownMenuItem>
	</DialogTrigger>
	<DialogContent class="sm:max-w-5xl">
		<DialogHeader>
			<DialogTitle>Node Config</DialogTitle>
			<DialogDescription>
				See in detail the metadata of this node
			</DialogDescription>
		</DialogHeader>
		<div class="text-wrap rounded-lg border p-4 text-sm sm:max-w-[59rem] bg-card">
			<code>
				<pre class="whitespace-pre-wrap break-words">
					{JSON.stringify(data, null, 2)}
				</pre>
			</code>
		</div>
	</DialogContent>
</Dialog>
