import { randomInt, randomUUID } from "node:crypto";
import { readFile } from "node:fs/promises";
import {
  expect,
  test,
  type APIRequestContext,
  type Locator,
  type Page,
  type Response,
} from "@playwright/test";
import { en, pl } from "../../packages/i18n/src/index.ts";
import { ownerCredentials } from "./setup.ts";

const invitationsPath = "/api/v1/invitations";
const channelsPath = "/api/v1/channels";
const unique = (prefix: string) => `${prefix} ${randomUUID().slice(0, 8)}`;

function apiResponse(method: string, path: string, status: number) {
  return (response: Response) =>
    response.request().method() === method &&
    new URL(response.url()).pathname === path &&
    response.status() === status;
}

async function signIn(page: Page) {
  const { username, password } = ownerCredentials();
  await page.goto("/");
  await page.getByRole("combobox", { name: en.language }).selectOption("en");
  await page.getByRole("button", { name: en.staffSignIn, exact: true }).click();
  await page.getByLabel(en.username, { exact: true }).fill(username);
  await page.getByLabel(en.password, { exact: true }).fill(password);
  await Promise.all([
    page.waitForResponse(apiResponse("POST", "/api/auth/sign-in/username", 200)),
    page.getByRole("button", { name: en.signIn, exact: true }).click(),
  ]);
  await expect(page.getByLabel(en.serverTools, { exact: true })).toBeVisible();
}

async function openOwner(page: Page) {
  const stored = process.env.YAPPER_E2E_OWNER_STATE;
  if (!stored) throw new Error("E2E owner session was not initialized.");
  const { cookies } = JSON.parse(stored) as Awaited<ReturnType<APIRequestContext["storageState"]>>;
  await page.context().addCookies(cookies);
  await page.goto("/");
  await expect(page.getByLabel(en.serverTools, { exact: true })).toBeVisible();
}

async function openTool(page: Page, name: string) {
  await page.getByLabel(en.serverTools, { exact: true }).click();
  await page.getByRole("button", { name, exact: true }).click();
}

async function inviteGuests(owner: Page, maxUses: number): Promise<string> {
  const tokenResponse = await owner.request.get("/api/auth/token");
  expect(tokenResponse.ok()).toBe(true);
  const { token } = (await tokenResponse.json()) as { token: string };
  const invitation = await owner.request.post(invitationsPath, {
    headers: { Authorization: `Bearer ${token}`, Origin: new URL(owner.url()).origin },
    data: { maxUses },
  });
  expect(invitation.status()).toBe(201);
  return ((await invitation.json()) as { token: string }).token;
}

async function join(page: Page, name: string, code: string) {
  await page.goto("/");
  await page.getByRole("combobox", { name: en.language }).selectOption("en");
  await page.getByRole("textbox", { name: en.nickname }).fill(name);
  await page.getByRole("textbox", { name: en.invitation }).fill(code);
  await page.getByRole("button", { name: en.joinAction }).click();
  await expect(page.getByRole("button", { name: "general", exact: true })).toBeVisible();
}

test("loads, refreshes, creates and revokes invitations", async ({ page, browserName }) => {
  // The loopback fixture shares the server's sign-in rate limit across all browsers.
  if (browserName === "chromium") await signIn(page);
  else await openOwner(page);
  const list = apiResponse("GET", invitationsPath, 200);
  await Promise.all([page.waitForResponse(list), openTool(page, en.admissionSettings)]);
  const panel = page.getByRole("region", { name: en.admissionSettings });
  const refresh = panel.getByRole("button", { name: en.refreshInvitations });
  await Promise.all([page.waitForResponse(list), refresh.click()]);
  const uses = randomInt(1000, 1_000_000_000).toString();
  await panel.getByRole("spinbutton", { name: en.invitationUses }).fill(uses);
  await Promise.all([
    page.waitForResponse(list),
    panel.getByRole("button", { name: en.createInvitation }).click(),
  ]);
  const code = panel.getByRole("textbox", { name: en.invitation });
  await expect(code).not.toHaveValue("");
  const created = panel.getByRole("listitem").filter({ hasText: `${en.remainingUses} ${uses}` });
  await expect(created).toHaveCount(1);
  await Promise.all([
    page.waitForResponse(list),
    created.getByRole("button", { name: en.revokeInvitation }).click(),
  ]);
  await expect(created.getByText(en.invitationRevoked)).toBeVisible();
  await expect(code).toBeHidden();
});

test("protects channel drafts and retries failed saves and archives", async ({ page }) => {
  await openOwner(page);
  await openTool(page, en.manageChannels);
  const panel = page.getByRole("region", { name: en.manageChannels });
  const form = panel.locator("#channel-editor");
  const channels = panel.getByRole("navigation", { name: en.channels, exact: true });
  const lounge = channels.getByRole("button", { name: "Lounge", exact: true });
  const name = form.getByRole("textbox", { name: en.channelName });
  const submit = form.locator("button[type=submit]");
  let createRequests = 0;
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === channelsPath) {
      createRequests++;
    }
  });

  await name.fill("  ");
  await submit.click();
  await expect(form.getByText(en.channelNameError)).toBeVisible();
  await expect(name).toBeFocused();
  expect(createRequests).toBe(0);

  await name.fill("Draft only");
  await lounge.click();
  const discard = page.getByRole("alertdialog", { name: en.discardChannelChanges });
  await discard.getByRole("button", { name: en.keepEditingChannel }).click();
  await expect(discard).toBeHidden();
  await expect(name).toHaveValue("Draft only");
  await expect(lounge).toBeFocused();
  await lounge.click();
  await discard.getByRole("button", { name: en.discardChannelEdits }).click();
  await expect(name).toHaveValue("Lounge");

  const category = unique("Browser category");
  const secondCategory = unique("Second category");
  await panel.locator("summary").filter({ hasText: en.category }).click();
  const categoryForm = panel.locator("form").filter({ has: page.getByLabel(en.categoryName) });
  for (const label of [category, secondCategory]) {
    await categoryForm.getByLabel(en.categoryName).fill(label);
    await categoryForm.getByRole("button", { name: en.create, exact: true }).click();
    await expect(panel.locator("option").filter({ hasText: label }).first()).toBeAttached();
  }

  await channels.getByRole("button", { name: en.newChannel }).click();
  const title = unique("Browser voice");
  await name.fill(`  ${title}  `);
  await form.getByRole("combobox", { name: en.channelKind }).selectOption("voice");
  await page.route(`**${channelsPath}`, (route) => route.fulfill({ status: 503, json: {} }), {
    times: 1,
  });
  await Promise.all([page.waitForResponse(apiResponse("POST", channelsPath, 503)), submit.click()]);
  await expect(panel.getByRole("alert")).toBeVisible();
  await expect(name).toHaveValue(`  ${title}  `);
  await Promise.all([page.waitForResponse(apiResponse("POST", channelsPath, 200)), submit.click()]);
  await expect(name).toHaveValue("");
  await channels.getByRole("button", { name: title, exact: true }).click();
  await expect(name).toHaveValue(title);

  const renamed = unique("Renamed voice");
  await name.fill(renamed);
  await expect(name).toHaveValue(renamed);
  await expect(submit).toBeEnabled();
  await form
    .getByRole("combobox", { name: en.category, exact: true })
    .selectOption({ label: category });
  const [patch] = await Promise.all([
    page.waitForResponse(
      (response) =>
        response.request().method() === "PATCH" &&
        new URL(response.url()).pathname.startsWith(`${channelsPath}/`),
    ),
    submit.click(),
  ]);
  expect(patch.ok()).toBe(true);
  const renamedRow = channels.getByRole("button", { name: `${renamed} ${category}`, exact: true });
  await expect(renamedRow).toHaveAttribute("aria-pressed", "true");
  await lounge.click();
  await renamedRow.click();
  await expect(
    form.getByRole("combobox", { name: en.category }).locator("option:checked"),
  ).toHaveText(category);

  await name.fill("Unsaved voice name");
  const categoryTrigger = page.getByRole("button", {
    name: `${en.categoryActions}: ${category}`,
    exact: true,
  });
  await categoryTrigger.click();
  await page.getByRole("menuitem", { name: en.rename, exact: true }).click();
  const renameCategory = page.getByRole("dialog", { name: en.rename, exact: true });
  await expect(renameCategory.getByLabel(en.categoryName)).toHaveValue(category);
  const newCategoryName = unique("Renamed category");
  await renameCategory.getByLabel(en.categoryName).fill(newCategoryName);
  await renameCategory.getByRole("button", { name: en.save, exact: true }).click();
  await expect(name).toHaveValue("Unsaved voice name");

  const categorySelect = panel.getByRole("combobox", { name: en.category, exact: true }).first();
  const options = categorySelect.locator("option");
  const order = () => options.allTextContents();
  await expect.poll(order).toEqual(expect.arrayContaining([newCategoryName, secondCategory]));
  const before = await order();
  const index = before.indexOf(newCategoryName);
  expect(before[index + 1]).toBe(secondCategory);
  let moveRequests = 0;
  page.on("request", (request) => {
    if (
      request.method() === "POST" &&
      /\/api\/v1\/categories\/[^/]+\/move$/.test(new URL(request.url()).pathname)
    )
      moveRequests++;
  });
  await page
    .getByRole("button", { name: `${en.categoryActions}: ${newCategoryName}`, exact: true })
    .click();
  await page.getByRole("menuitem", { name: en.moveDown }).click();
  await expect.poll(async () => (await order())[index]).toBe(secondCategory);
  await expect(page.getByRole("alert")).toHaveCount(0);
  expect(moveRequests).toBe(1);
  await expect(name).toHaveValue("Unsaved voice name");
  await name.fill(renamed);
  const currentRow = channels.getByRole("button", {
    name: `${renamed} ${newCategoryName}`,
    exact: true,
  });
  const archivePath = `${new URL(patch.url()).pathname}/archive`;
  let archiveRequests = 0;
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === archivePath) {
      archiveRequests++;
    }
  });

  await page.setViewportSize({ width: 390, height: 640 });
  const detail = panel.getByRole("heading", { name: renamed, exact: true });
  await panel.getByRole("button", { name: en.back, exact: true }).click();
  await expect(currentRow).toBeFocused();
  await currentRow.press("Enter");
  await expect(detail).toBeFocused();
  const archive = panel.getByRole("button", { name: en.archiveChannel });
  const confirmation = page.getByRole("alertdialog", { name: en.confirmArchive });
  const confirm = confirmation.getByRole("button", { name: en.archiveChannel });
  await archive.click();
  await expect(confirmation).toBeInViewport({ ratio: 1 });
  await expect(confirmation.getByText(en.archiveVoiceDescription)).toBeVisible();
  await expect(confirmation.getByRole("button", { name: en.cancel })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(confirmation).toBeHidden();
  await expect(archive).toBeFocused();
  expect(archiveRequests).toBe(0);

  await archive.click();
  let releaseFailure!: () => void;
  const allowFailure = new Promise<void>((resolve) => {
    releaseFailure = resolve;
  });
  await page.route(
    `**${archivePath}`,
    async (route) => {
      await allowFailure;
      await route.fulfill({ status: 503, json: {} });
    },
    { times: 1 },
  );
  try {
    await confirm.click();
    await expect(confirmation.getByRole("button", { name: en.archivingChannel })).toBeDisabled();
  } finally {
    releaseFailure();
  }
  await expect(confirmation.getByRole("alert")).toHaveText(en.errorUnavailable);
  await Promise.all([page.waitForResponse(apiResponse("POST", archivePath, 200)), confirm.click()]);
  await expect(confirmation).toBeHidden();
  await expect(detail).toBeFocused();
  await panel.getByRole("button", { name: en.back, exact: true }).click();
  await expect(currentRow).toBeFocused();
  await expect(currentRow).toHaveAttribute("aria-pressed", "true");
  expect(archiveRequests).toBe(2);
});

test("opens a targeted rename from the channel context menu", async ({ page }) => {
  await openOwner(page);
  const trigger = page.getByRole("button", { name: `${en.channelActions}: general`, exact: true });
  await trigger.focus();
  await page.keyboard.press("ArrowDown");
  const rename = page.getByRole("menuitem", { name: en.rename, exact: true });
  await expect(rename).toBeFocused();
  await expect(rename).toHaveCSS("outline-style", "solid");
  await page.keyboard.press("Escape");
  await expect(trigger).toBeFocused();

  await page.getByRole("button", { name: "general", exact: true }).click({ button: "right" });
  await rename.click();
  const editor = page.getByRole("dialog", { name: en.rename, exact: true });
  await expect(editor.getByLabel(en.channelName)).toHaveValue("general");
  await editor.getByLabel(en.channelName).fill("Unsaved channel name");
  await editor.getByRole("button", { name: en.cancel }).click();
  await expect(editor).toBeHidden();
  await expect(page.getByRole("button", { name: "general", exact: true })).toBeVisible();
});
test("archives a text channel and permanently deletes it for connected clients", async ({
  page,
  browser,
}) => {
  await openOwner(page);
  await openTool(page, en.manageChannels);
  const panel = page.getByRole("region", { name: en.manageChannels });
  const form = panel.locator("#channel-editor");
  const name = unique("Disposable channel");
  await form.getByLabel(en.channelName).fill(name);
  await form.getByRole("button", { name: en.create, exact: true }).click();
  const channel = page
    .getByRole("navigation", { name: en.textChannels })
    .getByRole("button", { name, exact: true });
  await expect(channel).toBeVisible();
  await panel.getByRole("button", { name: en.close, exact: true }).click();
  await channel.click();
  const composer = page.getByRole("textbox", { name: en.messagePlaceholder });
  await expect(composer).toHaveAttribute("placeholder", `${en.messagePlaceholder} #${name}`);
  const channelId = new URL(page.url()).searchParams.get("channel");
  expect(channelId).toBeTruthy();
  const deletePath = `${channelsPath}/${channelId}/delete`;
  const message = unique("Archived history");
  await composer.fill(message);
  await composer.press("Enter");
  await expect(page.getByText(message, { exact: true })).toBeVisible();

  const origin = new URL(page.url()).origin;
  const code = await inviteGuests(page, 1);
  const context = await browser.newContext({ baseURL: origin, locale: "en-US" });
  try {
    const guest = await context.newPage();
    await join(guest, unique("Archive reader"), code);
    await guest.getByRole("button", { name, exact: true }).click();
    await expect(guest.getByText(message, { exact: true })).toBeVisible();

    await guest.getByRole("button", { name: "general", exact: true }).click();
    const address = `https://example.com/${randomUUID()}`;
    await composer.fill(`See ${address}.`);
    await composer.press("Enter");
    const unreadChannel = guest.getByRole("button", { name: `${name} ${en.unreadMessages}` });
    await expect(unreadChannel).toBeVisible();
    await guest.reload();
    const reported = guest.waitForResponse((response) => response.url().endsWith("/read"));
    await unreadChannel.click();
    await expect(guest.getByRole("link", { name: address, exact: true })).toHaveAttribute(
      "href",
      address,
    );
    await expect(guest.getByRole("button", { name, exact: true })).toBeVisible();
    expect((await reported).ok()).toBe(true);
    await guest.getByRole("button", { name: "general", exact: true }).click();
    await guest.reload();
    await expect(guest.getByRole("button", { name, exact: true })).toBeVisible();
    await guest.getByRole("button", { name, exact: true }).click();
    const denied = await guest.request.post(deletePath, { headers: { Origin: origin }, data: {} });
    expect(denied.status()).toBe(403);

    await guest.getByRole("button", { name: en.createPoll }).click();
    const pollForm = guest.getByRole("dialog", { name: en.createPoll });
    const question = pollForm.getByRole("textbox", { name: en.pollQuestion });
    await question.fill("Where?");
    await pollForm.getByRole("textbox", { name: en.pollOption + " 1" }).fill("Here");
    await pollForm.getByRole("textbox", { name: en.pollOption + " 2" }).fill("There");
    const sendPoll = pollForm.getByRole("button", { name: en.sendPoll });
    await expect(sendPoll).toBeEnabled();

    await channel.click({ button: "right" });
    await page.getByRole("menuitem", { name: en.archiveChannel }).click();
    await page
      .getByRole("alertdialog", { name: en.confirmArchive })
      .getByRole("button", { name: en.archiveChannel })
      .click();
    await expect(pollForm.getByText(en.archivedNotice)).toBeVisible();
    await expect(question).toHaveValue("Where?");
    await expect(sendPoll).toBeDisabled();
    await pollForm.getByRole("button", { name: en.cancel }).click();
    await expect(pollForm).toBeHidden();
    await expect(guest.getByText(en.archivedNotice)).toBeVisible();
    await expect(guest.getByText(message, { exact: true })).toBeVisible();
    await expect(guest.getByRole("textbox", { name: en.messagePlaceholder })).toBeHidden();

    await openTool(page, en.manageChannels);
    const channels = panel.getByRole("navigation", { name: en.channels, exact: true });
    await channels.getByRole("button", { name, exact: true }).click();
    await page.setViewportSize({ width: 390, height: 640 });
    const deleteButton = panel.getByRole("button", { name: en.deleteChannel });
    const confirmation = page.getByRole("alertdialog", { name: en.confirmDeleteChannel });
    await deleteButton.click();
    await expect(confirmation).toBeInViewport({ ratio: 1 });
    await expect(confirmation.getByText(name, { exact: true })).toBeVisible();
    await confirmation.getByRole("button", { name: en.cancel }).click();
    await expect(confirmation).toBeHidden();
    await expect(guest.getByText(message, { exact: true })).toBeVisible();

    await deleteButton.click();
    await Promise.all([
      page.waitForResponse(apiResponse("POST", deletePath, 200)),
      confirmation.getByRole("button", { name: en.deleteChannel }).click(),
    ]);
    await expect(confirmation).toBeHidden();
    await expect(channels.getByRole("button", { pressed: true })).toBeFocused();
    await expect(channels.getByRole("button", { name, exact: true })).toHaveCount(0);
    await expect(guest.getByRole("button", { name: "general", exact: true })).toHaveAttribute(
      "aria-current",
      "page",
    );
    await expect(guest.getByText(message, { exact: true })).toBeHidden();
    await expect(guest.getByRole("button", { name, exact: true })).toHaveCount(0);
    const history = await guest.request.get(`${channelsPath}/${channelId}/timeline`);
    expect(history.ok()).toBe(true);
    expect((await history.json()).messages).toEqual([]);
  } finally {
    await context.close();
  }
});

test("opens staff sign-in for guests and verifies a newly provisioned moderator account", async ({
  page,
  browser,
  browserName,
}) => {
  await openOwner(page);
  await openTool(page, en.moderation);
  const panel = page.getByRole("region", { name: en.moderation });
  await panel.locator("summary").filter({ hasText: en.provisionModerator }).click();
  const username = `Mod_${randomUUID().slice(0, 8)}`;
  const password = randomUUID();
  await panel.getByLabel(en.username, { exact: true }).fill(username);
  await panel.getByLabel(en.password, { exact: true }).fill("too short");
  await panel.getByRole("button", { name: en.create, exact: true }).click();
  await expect(panel.getByRole("alert")).toHaveText(en.moderatorPasswordInvalid);
  await panel.getByLabel(en.password, { exact: true }).fill(password);
  await Promise.all([
    page.waitForResponse(apiResponse("POST", "/api/v1/moderators", 200)),
    panel.getByRole("button", { name: en.create, exact: true }).click(),
  ]);
  await expect(panel.getByRole("status")).toContainText(en.moderatorAccountReady);
  await expect(panel.getByRole("status")).toContainText(username);
  await panel.getByLabel(en.username, { exact: true }).fill(username);
  await panel.getByLabel(en.password, { exact: true }).fill(randomUUID());
  await Promise.all([
    page.waitForResponse(apiResponse("POST", "/api/v1/moderators", 409)),
    panel.getByRole("button", { name: en.create, exact: true }).click(),
  ]);
  await expect(panel.getByRole("alert")).toHaveText(en.moderatorUsernameConflict);

  const code = await inviteGuests(page, 1);
  const context = await browser.newContext({
    baseURL: new URL(page.url()).origin,
    locale: "en-US",
    viewport: { width: 390, height: 640 },
  });
  try {
    const guest = await context.newPage();
    await guest.goto("/");
    const nickname = unique("Moderator guest");
    await guest.getByLabel(en.nickname, { exact: true }).fill(nickname);
    await guest.getByLabel(en.invitation, { exact: true }).fill(code);
    await guest.getByRole("button", { name: en.joinAction }).click();
    const draft = guest.getByRole("textbox", { name: en.messagePlaceholder });
    await draft.fill("Guest draft");
    const drawer = guest.getByRole("button", { name: `${en.channels}: general` });
    await drawer.click();
    const signIn = guest.getByRole("button", { name: en.staffSignIn });
    const dialog = guest.getByRole("dialog", { name: en.staffSignIn });
    await signIn.click();
    await expect(dialog).toBeInViewport({ ratio: 1 });
    await dialog.getByRole("button", { name: en.cancel }).click();
    await expect(dialog).toBeHidden();
    await expect(signIn).toBeFocused();
    await guest.keyboard.press("Escape");
    await expect(drawer).toBeFocused();
    await expect(draft).toHaveValue("Guest draft");
    await drawer.click();

    // AUTH limits username sign-ins for the shared loopback address.
    if (browserName !== "chromium") return;
    const [grantResponse] = await Promise.all([
      guest.waitForResponse(apiResponse("POST", "/api/v1/voice/grant", 201)),
      guest.getByRole("button", { name: "Lounge", exact: true }).click(),
    ]);
    const { identity } = (await grantResponse.json()) as { identity: string };
    await expect(guest.getByRole("button", { name: en.unmute })).toBeEnabled({ timeout: 20_000 });
    await drawer.click();
    await signIn.click();
    await dialog.getByLabel(en.username, { exact: true }).fill(username);
    await dialog.getByLabel(en.password, { exact: true }).fill(password);
    const [, leave] = await Promise.all([
      guest.waitForResponse(apiResponse("POST", "/api/auth/sign-in/username", 200)),
      guest.waitForResponse(apiResponse("POST", "/api/v1/voice/leave", 200)),
      dialog.getByRole("button", { name: en.signIn, exact: true }).click(),
    ]);
    expect(leave.request().postDataJSON()).toEqual({ identity });
    expect(leave.request().headers().authorization).toBeUndefined();
    await expect(dialog).toBeHidden();
    await drawer.click();
    await expect(guest.locator("#workspace-profile")).toContainText(en.moderator);
    await openTool(guest, en.moderation);
    await expect(guest.getByRole("region", { name: en.moderation })).toBeVisible();
    await expect(guest.locator("summary").filter({ hasText: en.provisionModerator })).toHaveCount(
      0,
    );

    await drawer.click();
    const accountMenu = guest.getByRole("button", { name: en.account, exact: true });
    await accountMenu.click();
    await guest.getByRole("menuitem", { name: en.changePassword }).click();
    const change = guest.getByRole("dialog", { name: en.changePassword });
    const newPassword = randomUUID();
    const fillChange = async (current: string, repeated: string) => {
      await change.getByLabel(en.currentPassword, { exact: true }).fill(current);
      await change.getByLabel(en.newPassword, { exact: true }).fill(newPassword);
      await change.getByLabel(en.repeatPassword, { exact: true }).fill(repeated);
      await change.getByRole("button", { name: en.changePassword }).click();
    };
    await fillChange(password, randomUUID());
    await expect(change.getByRole("alert")).toHaveText(en.passwordMismatch);
    await fillChange(randomUUID(), newPassword);
    await expect(change.getByRole("alert")).toHaveText(en.errorCurrentPassword);
    await fillChange(password, newPassword);
    await expect(change.getByRole("status")).toHaveText(en.passwordChanged);
    await change.getByRole("button", { name: en.close }).click();

    await accountMenu.click();
    await guest.getByRole("menuitem", { name: en.signOutEverywhere }).click();
    await Promise.all([
      guest.waitForResponse(apiResponse("POST", "/api/auth/revoke-sessions", 200)),
      guest
        .getByRole("dialog", { name: en.signOutEverywhere })
        .getByRole("button", { name: en.signOutEverywhere })
        .click(),
    ]);
    await expect(guest.getByRole("button", { name: en.staffSignIn })).toBeVisible();
    await guest.reload();
    await drawer.click();
    await expect(guest.locator("#workspace-profile")).toContainText(nickname);

    await openTool(page, en.membersAndRoles);
    const roles = page.getByRole("region", { name: en.membersAndRoles });
    await roles.getByRole("searchbox", { name: en.searchRoles }).fill(username);
    const account = roles.getByRole("listitem").filter({ hasText: username });
    await Promise.all([
      page.waitForResponse(
        (response) =>
          response.request().method() === "POST" &&
          /\/api\/v1\/participants\/[^/]+\/moderate$/.test(new URL(response.url()).pathname) &&
          response.ok(),
      ),
      account.getByRole("button", { name: en.revokeModerator }).click(),
    ]);
    await expect(account.getByRole("button", { name: en.grantModerator })).toBeVisible();
    await openTool(page, en.moderation);
    await panel.locator("summary").filter({ hasText: en.provisionModerator }).click();
    await panel.getByLabel(en.username, { exact: true }).fill(username);
    await panel.getByLabel(en.password, { exact: true }).fill(newPassword);
    await panel.getByRole("button", { name: en.create, exact: true }).click();
    const result = panel.getByRole("status").filter({ hasText: en.moderatorAccountVerified });
    await expect(result).toContainText(`${username} · ${en.participant}`);
  } finally {
    await context.close();
  }
});

test("delivers a message between sessions and restores history after reload", async ({
  page,
  browser,
}) => {
  await openOwner(page);
  const code = await inviteGuests(page, 2);
  const first = await browser.newContext({ baseURL: new URL(page.url()).origin, locale: "en-US" });
  try {
    const second = await browser.newContext({
      baseURL: new URL(page.url()).origin,
      locale: "en-US",
    });
    try {
      const sender = await first.newPage();
      const recipient = await second.newPage();
      await join(sender, unique("Sender"), code);
      await join(recipient, unique("Recipient"), code);
      const message = unique("Flashwright chat próba");
      const composer = sender.getByRole("textbox", { name: en.messagePlaceholder });
      await composer.fill(message);
      await composer.press("Enter");
      await expect(composer).toHaveValue("");
      await expect(sender.getByText(message, { exact: true })).toBeVisible();
      await expect(recipient.getByText(message, { exact: true })).toBeVisible();
      const followUp = unique("Jeszcze jedno");
      await composer.fill(followUp);
      await composer.press("Enter");
      const continuation = recipient.getByRole("article").filter({ hasText: followUp });
      await expect(continuation).toHaveAttribute("data-grouped", "true");
      await recipient.reload();
      await expect(recipient.getByText(message, { exact: true })).toBeVisible();
      await expect(continuation).toHaveAttribute("data-grouped", "true");
      await recipient.getByRole("combobox", { name: en.language }).selectOption("pl");
      await expect(recipient.getByRole("textbox", { name: pl.messagePlaceholder })).toBeVisible();
      await recipient.setViewportSize({ width: 320, height: 640 });
      await recipient.getByRole("button", { name: pl.channels + ": general" }).click();
      await recipient.getByRole("button", { name: pl.appearance, exact: true }).click();
      await expect(recipient.getByRole("checkbox", { name: pl.denseChat })).toBeVisible();
      await recipient.getByRole("checkbox", { name: pl.denseChat }).check();
      await recipient.keyboard.press("Escape");
      await expect(recipient.getByRole("dialog", { name: pl.channels })).toBeVisible();
      await recipient.keyboard.press("Escape");
      await expect(recipient.locator(".chat-workspace")).toHaveAttribute("data-dense", "true");
      await expect(continuation).toBeVisible();

      // The right button opens the menu at the pointer, and deleting moves the focus on.
      const sent = sender.getByRole("article").filter({ hasText: followUp });
      const box = (await sent.boundingBox())!;
      const pointer = { x: 200, y: 8 };
      await sent.click({ button: "right", position: pointer });
      const remove = sender.getByRole("menuitem", { name: en.deleteMessage });
      const menu = (await remove.boundingBox())!;
      expect(Math.abs(menu.x - box.x - pointer.x)).toBeLessThan(24);
      await remove.click();
      await sent.locator("form").getByRole("button", { name: en.deleteMessage }).click();
      await expect(sent).toBeHidden();
      await expect(
        sender
          .getByRole("article")
          .filter({ hasText: message })
          .getByRole("button", { name: en.messageActions }),
      ).toBeFocused();
    } finally {
      await second.close();
    }
  } finally {
    await first.close();
  }
});

test("sends, previews and downloads files, and recovers from a failed upload", async ({
  page,
  browser,
}) => {
  await openOwner(page);
  const code = await inviteGuests(page, 1);
  const guest = await browser.newContext({ baseURL: new URL(page.url()).origin, locale: "en-US" });
  try {
    const sender = await guest.newPage();
    await join(sender, unique("Sender"), code);
    const photo = `${unique("photo")}.png`;
    const notes = `${unique("zażółć")}.txt`;
    const pixels = await sender.evaluate(async () => {
      const canvas = Object.assign(document.createElement("canvas"), { width: 1200, height: 800 });
      const context = canvas.getContext("2d")!;
      context.fillStyle = "#64dba0";
      context.fillRect(0, 0, 1200, 800);
      context.fillStyle = "#28282d";
      context.fillRect(300, 200, 600, 400);
      return canvas.toDataURL("image/png").split(",")[1]!;
    });
    let failures = 0;
    await sender.route("**/api/v1/attachments/*/content", (route) =>
      route.request().method() === "PUT" && failures++ === 0 ? route.abort() : route.continue(),
    );
    await sender.locator("input[type=file]").setInputFiles({
      name: photo,
      mimeType: "image/png",
      buffer: Buffer.from(pixels, "base64"),
    });
    const added = sender.getByRole("list", { name: en.addedFiles });
    await expect(added.getByRole("alert")).toHaveText(en.errorUnavailable);
    const send = sender.getByRole("button", { name: en.send, exact: true });
    await expect(send).toBeDisabled();
    await added.getByRole("button", { name: `${en.retryUpload}: ${photo}` }).click();

    const dropped = await sender.evaluateHandle((name) => {
      const transfer = new DataTransfer();
      transfer.items.add(new File(["Dropped text"], name, { type: "text/plain" }));
      return transfer;
    }, notes);
    const composer = sender.getByRole("textbox", { name: en.messagePlaceholder });
    await composer.dispatchEvent("drop", { dataTransfer: dropped });
    await expect(added.getByRole("listitem")).toHaveCount(2);
    const history = sender.getByRole("region", { name: en.messageHistory });
    await expect
      .poll(() =>
        history.evaluate((node) => node.scrollHeight - node.scrollTop - node.clientHeight),
      )
      .toBeLessThan(2);
    await expect(send).toBeEnabled();
    await send.click();
    await expect(added).toBeHidden();

    for (const reader of [sender, page]) {
      const preview = reader.getByRole("button", { name: `${en.enlargeImage}: ${photo}` });
      await expect(preview).toBeEnabled();
      await preview.click();
      const viewer = reader.getByRole("dialog", { name: photo });
      const shown = viewer.getByRole("img", { name: photo });
      await expect
        .poll(() => shown.evaluate((image: HTMLImageElement) => image.naturalWidth))
        .toBe(1200);
      await viewer.getByRole("button", { name: en.close }).click();
      await expect(viewer).toBeHidden();
      const [download] = await Promise.all([
        reader.waitForEvent("download"),
        reader.getByRole("button", { name: `${en.downloadFile}: ${notes}` }).click(),
      ]);
      // WebKit on macOS reports the name in decomposed form.
      expect(download.suggestedFilename().normalize()).toBe(notes);
      expect(await readFile(await download.path(), "utf8")).toBe("Dropped text");
    }

    const row = sender.getByRole("article").filter({ hasText: notes });
    await row.getByRole("button", { name: en.messageActions }).click();
    await sender.getByRole("menuitem", { name: en.deleteMessage }).click();
    await expect(row.getByText(en.confirmMessageDeleteFiles)).toBeVisible();
    await row.locator("form").getByRole("button", { name: en.deleteMessage }).click();
    await expect(page.getByText(notes, { exact: true })).toBeHidden();
  } finally {
    await guest.close();
  }
});

test("adds, shows and withdraws reactions, and keeps them in an archived channel", async ({
  page,
  browser,
}) => {
  await openOwner(page);
  const token = ((await (await page.request.get("/api/auth/token")).json()) as { token: string })
    .token;
  const channelName = unique("reactions");
  const headers = { Authorization: `Bearer ${token}`, Origin: new URL(page.url()).origin };
  const created = await page.request.post(channelsPath, {
    headers,
    data: { name: channelName, kind: "text", categoryId: "" },
  });
  expect(created.ok()).toBe(true);
  const code = await inviteGuests(page, 1);
  const guest = await browser.newContext({ baseURL: new URL(page.url()).origin, locale: "en-US" });
  try {
    const reader = await guest.newPage();
    const nickname = unique("Reader");
    await join(reader, nickname, code);
    for (const person of [page, reader])
      await person.getByRole("button", { name: channelName, exact: true }).click();
    const channelId = new URL(page.url()).searchParams.get("channel");
    const message = unique("Reaction target");
    const composer = page.getByRole("textbox", { name: en.messagePlaceholder });
    await composer.fill(message);
    await composer.press("Enter");
    const [ownerRow, readerRow] = [page, reader].map((person) =>
      person.getByRole("article").filter({ hasText: message }),
    ) as [Locator, Locator];

    // An edit that is open keeps its text when somebody reacts.
    await ownerRow.getByRole("button", { name: en.messageActions }).click();
    await page.getByRole("menuitem", { name: en.editMessage }).click();
    await readerRow.hover();
    await readerRow.getByRole("button", { name: en.addReaction }).click();
    await reader.getByRole("button", { name: "Heart", exact: true }).click();
    const heart = `Heart: ${nickname}`;
    await expect(readerRow.getByRole("button", { name: heart })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(ownerRow.getByRole("button", { name: heart })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
    await expect(ownerRow.getByText(en.latestMessage)).toBeHidden();
    await ownerRow.getByRole("button", { name: en.cancel }).click();

    await ownerRow.getByRole("button", { name: heart }).click();
    const both = readerRow.getByRole("button", { name: `${heart}, ` });
    await expect(both).toHaveText("❤️2");
    await both.click();
    await expect(readerRow.getByRole("button", { name: /^Heart/ })).toHaveText("❤️1");

    await readerRow.hover();
    await readerRow.getByRole("button", { name: en.addReaction }).click();
    await reader.getByRole("button", { name: en.moreReactions }).click();
    await expect(reader.getByRole("button", { name: "Thumbs down", exact: true })).toBeFocused();
    await reader.getByRole("button", { name: "Rocket", exact: true }).click();
    const rocket = ownerRow.getByRole("button", { name: `Rocket: ${nickname}` });
    await expect(rocket).toBeVisible();

    const archived = await page.request.post(`${channelsPath}/${channelId}/archive`, {
      headers,
    });
    expect(archived.ok()).toBe(true);
    await expect(readerRow.getByRole("button", { name: en.addReaction })).toBeHidden();
    await expect(rocket).toHaveAttribute("aria-disabled", "true");
    await readerRow.hover();
    await readerRow.getByRole("button", { name: en.whoReacted }).click();
    await expect(
      reader.getByRole("dialog").getByRole("list", { name: en.whoReacted }),
    ).toContainText(nickname);
  } finally {
    await guest.close();
  }
});

test("creates a poll, counts votes of two people and closes it", async ({ page, browser }) => {
  await openOwner(page);
  const code = await inviteGuests(page, 1);
  const guest = await browser.newContext({
    baseURL: new URL(page.url()).origin,
    locale: "en-US",
  });
  try {
    const reader = await guest.newPage();
    const nickname = unique("Voter");
    await join(reader, nickname, code);
    await reader.setViewportSize({ width: 390, height: 800 });
    const composer = page.getByRole("textbox", { name: en.messagePlaceholder });
    const draft = unique("Unsent");
    await composer.fill(draft);

    // The whole form works from the keyboard.
    const question = unique("Where?");
    const long = "x".repeat(80);
    await page.getByRole("button", { name: en.createPoll }).press("Enter");
    const form = page.getByRole("dialog", { name: en.createPoll });
    await expect(form.getByRole("textbox", { name: en.pollQuestion })).toBeFocused();
    await page.keyboard.type(question);
    await page.keyboard.press("Enter");
    await page.keyboard.type(long);
    await page.keyboard.press("Enter");
    await page.keyboard.type("Home");
    await page.keyboard.press("Enter");
    await expect(form.getByRole("textbox", { name: `${en.pollOption} 3` })).toBeFocused();
    await page.keyboard.type("Nowhere");
    await form.getByRole("button", { name: en.sendPoll }).press("Enter");
    await expect(form).toBeHidden();
    await expect(composer).toHaveValue(draft);

    const [ownerPoll, readerPoll] = [page, reader].map((person) =>
      person.getByRole("group", { name: question }),
    ) as [Locator, Locator];
    const option = (poll: Locator, text: string, votes: number) =>
      poll.getByRole("checkbox", { name: `${text}, ${en.pollVotes}: ${votes}` });
    await option(readerPoll, long, 0).dblclick();
    await expect(option(readerPoll, long, 1)).toBeChecked();
    await option(readerPoll, "Home", 0).click();
    await expect(option(ownerPoll, "Home", 1)).not.toBeChecked();
    await expect(ownerPoll).toContainText(nickname);
    await option(ownerPoll, "Home", 1).press("Space");
    await expect(option(readerPoll, "Home", 2)).toBeChecked();
    await expect(readerPoll).toContainText(`${en.pollVotes}: 3 · ${en.pollVoters}: 2`);
    await option(readerPoll, long, 1).click();
    await expect(option(ownerPoll, long, 0)).toBeVisible();
    expect(
      await reader.evaluate(
        () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
      ),
    ).toBe(true);

    await reader.reload();
    await expect(option(readerPoll, "Home", 2)).toBeChecked();
    await readerPoll.getByRole("button", { name: en.showVotes }).click();
    await expect(reader.getByRole("dialog", { name: en.pollVotes })).toContainText(nickname);

    const ownerRow = page.getByRole("article").filter({ hasText: question });
    await ownerRow.getByRole("button", { name: en.messageActions }).click();
    await expect(page.getByRole("menuitem", { name: en.editMessage })).toBeHidden();
    await page.getByRole("menuitem", { name: en.closePoll }).click();
    await expect(ownerRow.getByText(en.confirmClosePoll)).toBeVisible();
    await ownerRow.locator("form").getByRole("button", { name: en.closePoll }).click();
    await expect(readerPoll.getByText(en.pollClosed)).toBeVisible();
    await expect(readerPoll.getByRole("checkbox")).toHaveCount(0);
    await expect(ownerPoll).toContainText(`${en.pollVotes}: 2 · ${en.pollVoters}: 2`);
    await composer.fill("");
  } finally {
    await guest.close();
  }
});

test("turns uploads off and on again with the space for files", async ({ page }) => {
  await openOwner(page);
  await openTool(page, en.admissionSettings);
  const storage = page.getByRole("region", { name: en.fileStorage });
  const limit = storage.getByRole("spinbutton", { name: en.fileStorageLimit });
  const save = async (gigabytes: string) => {
    await limit.fill(gigabytes);
    await Promise.all([
      page.waitForResponse(apiResponse("POST", "/api/v1/attachment-storage", 200)),
      storage.getByRole("button", { name: en.save }).click(),
    ]);
    await expect(storage.getByText(en.fileStorageSaved)).toBeVisible();
  };
  const name = `${unique("notes")}.txt`;
  const added = page.getByRole("list", { name: en.addedFiles });
  try {
    await save("0");
    await page
      .locator("input[type=file]")
      .setInputFiles({ name, mimeType: "text/plain", buffer: Buffer.from("text") });
    await expect(added.getByRole("alert")).toHaveText(en.errorStorageFull);
  } finally {
    await save("5");
  }
  await added.getByRole("button", { name: `${en.retryUpload}: ${name}` }).click();
  await expect(page.getByRole("button", { name: en.send, exact: true })).toBeEnabled();
  await added.getByRole("button", { name: `${en.removeFile}: ${name}` }).click();
  await expect(added).toBeHidden();
});

test("reports message moderation failures and opens moderation for a banned author", async ({
  page,
  browser,
}) => {
  await openOwner(page);
  const origin = new URL(page.url()).origin;
  const code = await inviteGuests(page, 1);
  const context = await browser.newContext({ baseURL: origin, locale: "en-US" });
  try {
    const guest = await context.newPage();
    const nickname = unique("Moderated author");
    await join(guest, nickname, code);
    const chat = guest.getByRole("textbox", { name: en.messagePlaceholder });
    const message = unique("Retained message");
    await chat.fill(message);
    await chat.press("Enter");
    const row = page.getByRole("article").filter({ hasText: message });
    const trigger = row.getByRole("button", { name: `${en.participantActions}: ${nickname}` });
    const loadParticipant = (url: URL) =>
      url.pathname === "/api/v1/participants" && url.searchParams.has("target");
    await page.route(
      loadParticipant,
      (route) =>
        route.fulfill({
          status: 503,
          json: { code: "service_unavailable" },
        }),
      { times: 1 },
    );
    await trigger.click();
    await expect(page.getByRole("alert")).toHaveText(en.errorUnavailable);
    await page.keyboard.press("Escape");

    await trigger.click();
    await page.getByRole("menuitem", { name: en.forceMute }).click();
    await expect(page.getByRole("status").filter({ hasText: en.moderationSaved })).toBeVisible();
    await expect(page.getByRole("alert")).toHaveCount(0);

    const { participant } = await (await guest.request.get("/api/v1/me")).json();
    const { token } = await (await page.request.get("/api/auth/token")).json();
    const ban = await page.request.post(`/api/v1/participants/${participant.id}/moderate`, {
      headers: { Origin: origin, Authorization: `Bearer ${token}` },
      data: { action: "ban" },
    });
    expect(ban.ok()).toBe(true);
    await trigger.click();
    await page.getByRole("menuitem", { name: en.moderation, exact: true }).click();
    const moderation = page.getByRole("region", { name: en.moderation });
    await expect(moderation.getByRole("button", { name: en.unban })).toBeVisible();
  } finally {
    await context.close();
  }
});

test("refreshes an open moderation audit after a scoped voice removal", async ({
  page,
  browser,
}) => {
  await openOwner(page);
  const origin = new URL(page.url()).origin;
  const code = await inviteGuests(page, 1);
  const context = await browser.newContext({ baseURL: origin, locale: "en-US" });
  try {
    const guest = await context.newPage();
    const nickname = unique("Voice audit guest");
    await join(guest, nickname, code);
    const membership = await guest.request.get("/api/v1/me");
    expect(membership.ok()).toBe(true);
    const { participant, channels } = await membership.json();
    const channelId = channels.find((channel: { name: string }) => channel.name === "Lounge").id;
    const grant = await guest.request.post("/api/v1/voice/grant", {
      headers: { Origin: origin },
      data: { channelId },
    });
    expect(grant.ok()).toBe(true);
    const { identity } = await grant.json();

    const auditResponse = apiResponse("GET", "/api/v1/moderation/audit", 200);
    await Promise.all([page.waitForResponse(auditResponse), openTool(page, en.moderation)]);
    const audit = page
      .locator("details")
      .filter({ has: page.getByText(en.moderationAudit, { exact: true }) });
    await audit.getByText(en.moderationAudit, { exact: true }).click();
    const removal = audit
      .getByRole("listitem")
      .filter({ hasText: en.removeFromVoice })
      .filter({ has: page.locator(`span[title$=" → ${participant.id}"]`) });
    await expect(removal).toHaveCount(0);

    const auth = await page.request.get("/api/auth/token");
    expect(auth.ok()).toBe(true);
    const { token } = await auth.json();
    const remove = () =>
      page.request.post(`/api/v1/participants/${participant.id}/remove-from-voice`, {
        headers: { Origin: origin, Authorization: `Bearer ${token}` },
        data: { channelId, mediaIdentity: identity },
      });
    const [result] = await Promise.all([remove(), page.waitForResponse(auditResponse)]);
    expect(result.ok()).toBe(true);
    expect(await result.json()).toMatchObject({ removed: true });
    await expect(removal).toBeVisible();
    const stale = await remove();
    expect(stale.ok()).toBe(true);
    expect(await stale.json()).toMatchObject({ removed: false });
  } finally {
    await context.close();
  }
});

test("joins voice muted, switches microphone modes and leaves", async ({ page, browser }) => {
  await openOwner(page);
  const code = await inviteGuests(page, 1);
  const context = await browser.newContext({
    baseURL: new URL(page.url()).origin,
    locale: "en-US",
  });
  try {
    const guest = await context.newPage();
    await join(guest, unique("Voice guest"), code);
    await guest.getByRole("button", { name: "Lounge", exact: true }).click();
    const mute = guest.getByRole("button", { name: en.unmute });
    await expect(mute).toBeEnabled({ timeout: 20_000 });
    const pushToTalk = guest.getByRole("checkbox", { name: new RegExp(en.pushToTalk, "i") });
    await expect(pushToTalk).toBeHidden();
    await expect(guest.locator(".voice-controls button").last()).toHaveAttribute(
      "aria-label",
      en.leaveVoice,
    );
    const leave = guest.getByRole("button", { name: en.leaveVoice });
    const wide = guest.viewportSize()!;
    await guest.setViewportSize({ width: 320, height: 640 });
    await expect(leave).toBeInViewport({ ratio: 1 });
    await guest.setViewportSize(wide);
    await guest.getByRole("button", { name: en.voiceDetails }).click();
    // Stage 7 moves the switch inside the Audio settings disclosure.
    const audioSettings = guest.locator("summary").getByText("Audio settings", { exact: true });
    if (await audioSettings.isVisible()) await audioSettings.click();
    await pushToTalk.press("Space");
    await expect(pushToTalk).toBeChecked();
    await expect(mute).toBeHidden();
    await pushToTalk.press("Space");
    await expect(pushToTalk).not.toBeChecked();
    await expect(mute).toBeVisible();
    await Promise.all([
      guest.waitForResponse(apiResponse("POST", "/api/v1/voice/leave", 200)),
      leave.click(),
    ]);
    await expect(leave).toBeHidden();
  } finally {
    await context.close();
  }
});

test("shows muted participants joining and leaving voice without delay", async ({
  page,
  browser,
}) => {
  await openOwner(page);
  const code = await inviteGuests(page, 2);
  const options = { baseURL: new URL(page.url()).origin, locale: "en-US" };
  const contexts = await Promise.all([browser.newContext(options), browser.newContext(options)]);
  try {
    const [watcher, guest] = await Promise.all(contexts.map((context) => context.newPage()));
    if (!watcher || !guest) throw new Error("The voice pages are missing.");
    const name = unique("Quick guest");
    await join(watcher, unique("Voice watcher"), code);
    await join(guest, name, code);
    const enter = async (target: Page) => {
      await target.getByRole("button", { name: "Lounge", exact: true }).click();
      await expect(target.getByRole("button", { name: en.unmute })).toBeEnabled({
        timeout: 20_000,
      });
    };
    await enter(watcher);
    const listed = watcher.locator(".channel-people").getByTitle(name, { exact: true });
    // LiveKit batches silent participants every 3 seconds. One round could hit the
    // end of a batch by chance, so several have to be quick.
    for (let round = 0; round < 4; round++) {
      await enter(guest);
      await expect(listed).toBeVisible({ timeout: 1_000 });
      await guest.getByRole("button", { name: en.leaveVoice }).click();
      await expect(listed).toBeHidden({ timeout: 1_000 });
    }
  } finally {
    await Promise.all(contexts.map((context) => context.close()));
  }
});

test("persists local chat appearance and restores defaults", async ({ page }) => {
  await openOwner(page);
  const trigger = page.getByRole("button", { name: en.appearance, exact: true });
  const workspace = page.locator(".chat-workspace");
  await trigger.click();
  await page.getByRole("checkbox", { name: en.denseChat }).check();
  await page.getByRole("checkbox", { name: en.neutralAvatars }).check();
  await page.reload();
  await expect(workspace).toHaveAttribute("data-dense", "true");
  await expect(workspace).toHaveAttribute("data-neutral", "true");
  await trigger.click();
  await page.getByRole("button", { name: en.resetAppearance }).click();
  await expect(workspace).toHaveAttribute("data-dense", "false");
  await expect(workspace).toHaveAttribute("data-neutral", "false");
});

test("searches an old message in another channel and extends its window to reply", async ({
  page,
  browser,
}) => {
  test.setTimeout(180_000);
  await openOwner(page);
  const { token } = (await (await page.request.get("/api/auth/token")).json()) as { token: string };
  const headers = { Authorization: `Bearer ${token}`, Origin: new URL(page.url()).origin };
  const channelName = unique("search");
  const created = await page.request.post(channelsPath, {
    headers,
    data: { name: channelName, kind: "text", categoryId: "" },
  });
  expect(created.ok()).toBe(true);
  const catalog = (await (await page.request.get("/api/v1/me", { headers })).json()) as {
    channels: { id: string; name: string }[];
  };
  const channelId = catalog.channels.find((channel) => channel.name === channelName)!.id;
  const code = await inviteGuests(page, 1);
  const guest = await browser.newContext({ baseURL: new URL(page.url()).origin, locale: "en-US" });
  const target = unique("Searchable needle");
  try {
    const writer = await guest.newPage();
    await join(writer, unique("Writer"), code);
    for (let index = 0; index < 106; index++) {
      // Respect the participant allowance while seeding more than two pages.
      if (index >= 18) await new Promise((resolve) => setTimeout(resolve, 510));
      const sent = await writer.request.post(`${channelsPath}/${channelId}/messages`, {
        headers: { Origin: new URL(page.url()).origin },
        data: { requestId: randomUUID(), body: index === 0 ? target : `Later message ${index}` },
      });
      expect(sent.status(), `Seed message ${index}`).toBe(200);
    }
    let searches = 0;
    page.on("request", (request) => {
      if (
        request.method() === "POST" &&
        new URL(request.url()).pathname === "/api/v1/messages/search"
      )
        searches++;
    });
    for (const narrow of [false, true]) {
      await page.goto("/");
      const t = narrow ? pl : en;
      if (narrow) {
        await page.getByRole("combobox", { name: en.language }).selectOption("pl");
        await page.setViewportSize({ width: 390, height: 844 });
      }
      if (narrow) await page.keyboard.press("ControlOrMeta+k");
      else await page.getByRole("button", { name: t.searchMessages, exact: true }).click();
      const dialog = page.getByRole("dialog", { name: t.searchMessages });
      const input = dialog.getByRole("textbox", { name: t.searchMessages });
      await expect(input).toBeFocused();
      // Without this, the browser moves the cursor to its own search field.
      const taken = await page.evaluate(
        () =>
          !window.dispatchEvent(
            new KeyboardEvent("keydown", { key: "k", ctrlKey: true, cancelable: true }),
          ),
      );
      expect(taken).toBe(true);
      expect(await dialog.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
      const previousSearches = searches;
      await input.fill(target);
      expect(searches).toBe(previousSearches);
      await input.press("Enter");
      const result = dialog.getByRole("button").filter({ hasText: target });
      await expect(result).toHaveCount(1);
      expect(searches).toBe(previousSearches + 1);
      if (narrow) {
        await input.press("ArrowDown");
        await expect(result).toBeFocused();
        await page.keyboard.press("Enter");
      } else await result.click();
      await expect(dialog).toHaveCount(0);
      const row = page.getByRole("article").filter({ hasText: target });
      await expect(row).toBeVisible();
      await expect(row).toBeFocused();
      await expect(page.getByRole("button", { name: t.backToNewest, exact: true })).toBeVisible();
      if (narrow) {
        await expect
          .poll(async () => {
            await page.keyboard.press("PageDown");
            return page.getByRole("button", { name: t.backToNewest, exact: true }).count();
          })
          .toBe(0);
      } else {
        const articles = page.getByRole("article");
        const loadNewer = page.getByRole("button", { name: t.loadNewer, exact: true });
        const opened = await articles.count();
        await loadNewer.click();
        await expect.poll(() => articles.count()).toBeGreaterThan(opened);
        // Reaching the newest page must not skip the messages that were just loaded.
        while (await loadNewer.count()) {
          const loaded = await articles.count();
          const lastRead = await page.evaluate(() => {
            const history = document.querySelector(".message-history")!;
            const last = [...history.querySelectorAll<HTMLElement>("[data-message]")].at(-1)!;
            history.scrollTop = history.scrollHeight;
            return last.dataset.message;
          });
          await expect.poll(() => articles.count()).toBeGreaterThan(loaded);
          await expect(page.locator(`[data-message="${lastRead}"]`)).toBeInViewport();
        }
      }
      await expect(page.getByRole("button", { name: t.backToNewest, exact: true })).toHaveCount(0);
      const reply = unique("Found reply");
      const composer = page.getByRole("textbox", { name: t.messagePlaceholder });
      if (narrow) {
        for (let tabs = 0; tabs < 12; tabs++) {
          if (await composer.evaluate((node) => node === document.activeElement)) break;
          await page.keyboard.press("Shift+Tab");
        }
        await expect(composer).toBeFocused();
      }
      await composer.fill(reply);
      await composer.press("Enter");
      await expect(page.getByRole("article").filter({ hasText: reply })).toBeVisible();
    }
    async function openResult(text: string) {
      await page.getByRole("button", { name: pl.searchMessages, exact: true }).click();
      const dialog = page.getByRole("dialog", { name: pl.searchMessages });
      await dialog.getByRole("textbox", { name: pl.searchMessages }).fill(text);
      await page.keyboard.press("Enter");
      // Earlier browser projects left the same texts in the shared installation.
      await dialog.getByRole("button").filter({ hasText: text }).first().click();
      const row = page.getByRole("article").filter({ hasText: text });
      await expect(row).toBeFocused();
      // The first size report of a new history must not scroll away from the target.
      await page.evaluate(
        () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
      );
      await expect(row).toBeInViewport();
    }
    const newest = page.getByRole("article").last();
    // The target is on the newest page of a channel that this visit has not opened yet.
    await page.goto("/");
    await openResult("Later message 85");
    await expect(page.getByRole("button", { name: pl.backToNewest, exact: true })).toHaveCount(0);
    // The target is already loaded in the open channel.
    await openResult("Later message 90");
    // There is no live history yet, so it loads after the window closes.
    await page.goto("/");
    await openResult(target);
    await page.getByRole("button", { name: pl.backToNewest }).click();
    await expect(page.getByRole("button", { name: pl.backToNewest, exact: true })).toHaveCount(0);
    await expect(newest).toContainText("Found reply");
    await expect(newest).toBeInViewport();
  } finally {
    await guest.close();
  }
});
