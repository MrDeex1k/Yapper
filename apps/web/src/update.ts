/**
 * Loads the page again if the server has published another build. A deployment removes the files
 * of the previous one, so a tab from before it cannot load the parts it has not needed yet.
 */
export async function reloadIfUpdated(allowReload: () => boolean) {
  const entry = document
    .querySelector('script[type="module"][src]')
    ?.getAttribute("src")
    ?.split("/")
    .at(-1);
  if (!entry) return false;
  try {
    const response = await fetch(location.pathname, { cache: "no-store" });
    if (!response.ok || (await response.text()).includes(entry)) return false;
  } catch {
    return false;
  }
  if (!allowReload()) return false;
  location.reload();
  return true;
}
