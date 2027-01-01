import { test } from "@playwright/test";
import { RESUME_QUESTION } from "../resumeQuestion";

for (const [name, run] of Object.entries(RESUME_QUESTION)) test(name, ({ page }) => run(page));
