import { randomInt, randomUUID } from "node:crypto";
import { expect, test, type APIRequestContext, type Page, type Response } from "@playwright/test";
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
  const chooser = panel.getByRole("combobox", { name: en.channel, exact: true });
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
  await chooser.selectOption({ label: "Lounge" });
  const discard = page.getByRole("alertdialog", { name: en.discardChannelChanges });
  await discard.getByRole("button", { name: en.keepEditingChannel }).click();
  await expect(discard).toBeHidden();
  await expect(name).toHaveValue("Draft only");
  await expect(chooser).toBeFocused();
  await chooser.selectOption({ label: "Lounge" });
  await discard.getByRole("button", { name: en.discardChannelEdits }).click();
  await expect(name).toHaveValue("Lounge");

  const category = unique("Browser category");
  const categoryForm = panel.locator("form").filter({ has: page.getByLabel(en.categoryName) });
  await categoryForm.getByLabel(en.categoryName).fill(category);
  await categoryForm.getByRole("button", { name: en.create, exact: true }).click();
  await expect(panel.locator("option").filter({ hasText: category }).first()).toBeAttached();

  await chooser.selectOption("");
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
  await chooser.selectOption({ label: title });
  await expect(name).toHaveValue(title);

  const renamed = unique("Renamed voice");
  await name.fill(renamed);
  await form
    .getByRole("combobox", { name: en.category, exact: true })
    .selectOption({ label: category });
  await submit.click();
  await expect(chooser.locator("option:checked")).toHaveText(renamed);
  await chooser.selectOption({ label: "Lounge" });
  await chooser.selectOption({ label: renamed });
  await expect(
    form.getByRole("combobox", { name: en.category }).locator("option:checked"),
  ).toHaveText(category);
  const archivePath = `${channelsPath}/${await chooser.inputValue()}/archive`;
  let archiveRequests = 0;
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === archivePath) {
      archiveRequests++;
    }
  });

  await page.setViewportSize({ width: 390, height: 640 });
  const archive = panel.getByRole("button", { name: en.archiveChannel });
  const confirmation = page.getByRole("alertdialog", { name: en.confirmArchive });
  const confirm = confirmation.getByRole("button", { name: en.archiveChannel });
  await archive.click();
  await expect(confirmation).toBeInViewport({ ratio: 1 });
  await expect(confirmation.getByText(en.archiveVoiceDescription)).toBeVisible();
  await expect(confirmation.getByRole("button", { name: en.cancel })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(confirmation).toBeHidden();
  await expect(chooser).toBeFocused();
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
  await expect(chooser.locator("option:checked")).toHaveText(`${renamed} (${en.archived})`);
  await expect(chooser).toBeFocused();
  expect(archiveRequests).toBe(2);
});

test("opens the specific channel editor from its context menu", async ({ page }) => {
  await openOwner(page);
  const trigger = page
    .getByRole("navigation", { name: en.textChannels })
    .getByRole("button", { name: en.channelActions })
    .first();
  await trigger.focus();
  await page.keyboard.press("ArrowDown");
  const menuItem = page.getByRole("menuitem", { name: en.manageChannels });
  await expect(menuItem).toBeFocused();
  await expect(menuItem).toHaveCSS("outline-style", "solid");
  await page.keyboard.press("Escape");

  await page.getByRole("button", { name: "general", exact: true }).click({ button: "right" });
  await menuItem.click();
  const panel = page.getByRole("region", { name: en.manageChannels });
  const name = panel.locator("#channel-editor").getByLabel(en.channelName);
  await expect(name).toHaveValue("general");
  await name.fill("Unsaved channel name");
  await page.getByRole("button", { name: "Lounge", exact: true }).click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: en.manageChannels })).toHaveCount(0);
  await expect(name).toHaveValue("Unsaved channel name");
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
  const channel = page.getByRole("button", { name, exact: true });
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
    const denied = await guest.request.post(deletePath, { headers: { Origin: origin }, data: {} });
    expect(denied.status()).toBe(403);

    await channel.click({ button: "right" });
    await page.getByRole("menuitem", { name: en.manageChannels }).click();
    await panel.getByRole("button", { name: en.archiveChannel }).click();
    await page
      .getByRole("alertdialog", { name: en.confirmArchive })
      .getByRole("button", { name: en.archiveChannel })
      .click();
    await expect(guest.getByText(en.archivedNotice)).toBeVisible();
    await expect(guest.getByText(message, { exact: true })).toBeVisible();
    await expect(guest.getByRole("textbox", { name: en.messagePlaceholder })).toBeHidden();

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
    await expect(panel.getByRole("combobox", { name: en.channel, exact: true })).toHaveValue("");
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
    await expect(draft).toHaveValue("Guest draft");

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
    await guest.getByRole("button", { name: en.signOut }).click();
    await expect(guest.getByRole("button", { name: en.staffSignIn })).toBeVisible();
    await guest.reload();
    await drawer.click();
    await expect(guest.locator("#workspace-profile")).toContainText(nickname);

    await panel.getByRole("combobox", { name: en.chooseParticipant }).selectOption({
      label: `${username} (${en.moderator})`,
    });
    await Promise.all([
      page.waitForResponse(
        (response) =>
          response.request().method() === "POST" &&
          /\/api\/v1\/participants\/[^/]+\/moderate$/.test(new URL(response.url()).pathname) &&
          response.ok(),
      ),
      panel.getByRole("button", { name: en.revokeModerator }).click(),
    ]);
    await panel.getByLabel(en.username, { exact: true }).fill(username);
    await panel.getByLabel(en.password, { exact: true }).fill(password);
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
      await expect(sender.getByText(message, { exact: true })).toBeVisible();
      await expect(recipient.getByText(message, { exact: true })).toBeVisible();
      await expect(composer).toHaveValue("");
      await recipient.reload();
      await expect(recipient.getByText(message, { exact: true })).toBeVisible();
      await recipient.getByRole("combobox", { name: en.language }).selectOption("pl");
      await expect(recipient.getByRole("textbox", { name: pl.messagePlaceholder })).toBeVisible();
    } finally {
      await second.close();
    }
  } finally {
    await first.close();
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
    const leave = guest.getByRole("button", { name: en.leaveVoice });
    await Promise.all([
      guest.waitForResponse(apiResponse("POST", "/api/v1/voice/leave", 200)),
      leave.click(),
    ]);
    await expect(leave).toBeHidden();
  } finally {
    await context.close();
  }
});
