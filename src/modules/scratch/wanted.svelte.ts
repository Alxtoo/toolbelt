// The note another window asked for (open_main's view "scratch:<id>", or "scratch" for the scratchpad itself: id null),
// until the Scratchpad page has opened it.
export const wanted = $state<{ note: { id: number | null } | null }>({ note: null });
