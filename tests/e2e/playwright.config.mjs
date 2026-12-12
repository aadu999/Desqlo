import { defineConfig } from "@playwright/test";

const channel = process.env.DESQLO_E2E_CHANNEL ?? "chrome";

export default defineConfig({
  testDir: ".",
  testMatch: /.*\.spec\.mjs$/,
  outputDir: "test-results",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 180_000,
  expect: { timeout: 15_000 },
  reporter: [["list"]],
  use: {
    baseURL: process.env.DESQLO_E2E_URL || "http://localhost:8091",
    headless: true,
    ...(process.env.DESQLO_E2E_BROWSER_PATH
      ? { launchOptions: { executablePath: process.env.DESQLO_E2E_BROWSER_PATH } }
      : channel ? { channel } : {}),
    viewport: { width: 1280, height: 800 },
    acceptDownloads: true,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
});
