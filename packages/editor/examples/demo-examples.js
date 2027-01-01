// Opens curated .rsk examples in /demo/ from ?example=<slug> or the toolbar.

const DIRTY = "This tab has unsaved changes. Save your drawing or open a new blank tab first.";
const SWITCHED =
  "The active tab changed while loading the example, so nothing was replaced. Switch to a blank tab and try again.";

export function setupExamples(editor, { onOpen } = {}) {
  const select = document.getElementById("demo-example");
  const button = document.getElementById("demo-open-example");
  const status = document.getElementById("demo-example-status");
  const examples = new Map(
    [...select.options]
      .filter((option) => option.value)
      .map((option) => [option.value, option.textContent.trim() || option.value]),
  );

  let loading = false;

  async function open(slug) {
    const label = examples.get(slug);
    if (!label || loading) return;

    loading = select.disabled = button.disabled = true;
    status.textContent = "";
    try {
      const active = (await editor.documents()).find((doc) => doc.active);
      if (!active) throw new Error("no active drawing tab");
      if (active.dirty) {
        status.textContent = DIRTY;
        return;
      }
      const response = await fetch(new URL("./samples/" + slug + ".rsk", document.baseURI));
      const type = response.headers?.get("content-type")?.toLowerCase() ?? "";
      if (!response.ok || type.startsWith("text/html"))
        throw new Error(`download failed (HTTP ${response.status})`);
      await editor.load(await response.text(), "rsk", {
        document: active.id,
        name: `${slug}.rsk`,
        protectUnsaved: true,
      });
      onOpen?.(slug);
      await editor.focus({ preventScroll: true });
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      status.textContent = /unsaved|drawing changed/i.test(detail)
        ? DIRTY
        : /tab in front|another tab|tab was closed/i.test(detail)
          ? SWITCHED
          : `Could not open ${label}: ${detail}. You can keep drawing here.`;
    } finally {
      loading = select.disabled = button.disabled = false;
    }
  }

  button.addEventListener("click", (event) => {
    event.preventDefault();
    if (loading) return;
    if (!select.value) {
      status.textContent = "Choose an example from the list first.";
      select.focus();
      return;
    }
    void open(select.value);
  });
  select.addEventListener("change", () => (status.textContent = ""));

  const requested = new URLSearchParams(location.search).get("example");
  if (requested && examples.has(requested)) {
    select.value = requested;
    return open(requested);
  }
}
