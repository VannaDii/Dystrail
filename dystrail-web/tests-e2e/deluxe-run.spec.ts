import { test, expect, type Page } from '@playwright/test';

const path = (page: Page) => new URL(page.url()).pathname;

async function press(page: Page, card: number, times: number) {
  const add = page.locator('.store-card').nth(card).locator('.store-qty-btn').nth(1);
  for (let n = 0; n < times; n++) await add.click();
}

async function crossRiver(page: Page) {
  const day = () => page.locator('#main').innerText().then((text) => text.match(/Day \d+/)?.[0]);
  const before = await day();
  for (const label of ['Take the ferry', 'Caulk the wagon', 'Ford the river']) {
    await page.getByText(label).first().click();
    await page.waitForTimeout(200);
    if (!path(page).endsWith('/crossing') || (await day()) !== before) return;
  }
}

test('a new game plays on Oregon Trail Deluxe rules from the first store to the end of the run', async ({ page }) => {
  test.setTimeout(120_000);
  await page.addInitScript(() => {
    localStorage.setItem('dystrail.locale', 'en');
    localStorage.setItem('dystrail.hc', '0');
  });
  await page.goto('./');
  await page.locator('[data-testid="boot-screen"] kbd').waitFor();
  await page.keyboard.press('Enter');
  await page.getByRole('menuitem', { name: /Start Journey/ }).click();
  await page.getByRole('radio').first().click();
  await page.locator('#persona-continue').click();
  await page.getByText('Classic').first().click();
  await page.getByText('Continue').first().click();

  await expect(page).toHaveURL(/\/store$/);
  await expect(page.locator('#main')).toContainText('$1,600.00');
  await press(page, 0, 6);
  await press(page, 1, 20);
  await press(page, 2, 10);
  for (const spare of [4, 5, 6]) await press(page, spare, 1);
  await expect(page.locator('.store-card').nth(1).locator('.store-qty')).toHaveText('1000');
  await expect(page.locator('#main')).toContainText('Total: $450.00');
  await page.getByRole('button', { name: /Checkout/ }).click();
  await expect(page).toHaveURL(/\/travel$/);

  await page.goBack();
  await expect(page).toHaveURL(/\/travel$/);
  await expect(page.getByRole('button', { name: /Travel Next Leg/ })).toBeVisible();

  page.setDefaultTimeout(5_000);
  const seen = new Set<string>();
  for (let step = 0; step < 400 && !path(page).endsWith('/result'); step++) {
    const screen = path(page).split('/').pop()!;
    seen.add(screen);
    try {
      if (screen === 'travel') {
        // A wagon stopped for a part cannot travel; it trades until the part arrives.
        const travel = page.getByRole('button', { name: /Travel Next Leg/ });
        if (await travel.isEnabled()) await travel.click();
        else await page.getByRole('button', { name: 'Trade', exact: true }).click();
      } else if (screen === 'store') {
        const food = page.locator('.store-card').nth(1).locator('.store-qty-btn').nth(1);
        for (let n = 0; n < 12 && (await food.isEnabled()); n++) await food.click();
        const checkout = page.getByRole('button', { name: /Checkout/ });
        if (await checkout.isEnabled()) await checkout.click();
        else await page.getByRole('button', { name: /Leave Store/ }).click();
      } else if (screen === 'crossing') {
        await crossRiver(page);
      } else if (screen === 'route') {
        await page.getByText(/^1\)/).first().click();
      } else if (screen === 'encounter') {
        await page.locator('#main button:not([disabled])').first().click();
      } else {
        throw new Error(`unexpected screen: ${screen}`);
      }
    } catch (error) {
      // The screen changed under the click; read it again on the next pass.
      if (path(page).endsWith(`/${screen}`)) throw error;
    }
    await page.waitForTimeout(60);
  }

  await expect(page).toHaveURL(/\/result$/);
  expect([...seen].sort()).toEqual(expect.arrayContaining(['crossing', 'store', 'travel']));
  const result = await page.locator('#main').innerText();
  const miles = Number(result.match(/Miles Traveled\s+([\d,]+)/)?.[1].replace(/,/g, ''));
  const days = Number(result.match(/Days\s+(\d+)/)?.[1]);
  expect(miles).toBeGreaterThan(300);
  expect(days).toBeGreaterThan(20);
});
