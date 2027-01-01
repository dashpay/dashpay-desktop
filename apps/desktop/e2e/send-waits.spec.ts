import { test } from "@playwright/test";
import { sendWaits } from "./sendWaits";

sendWaits(test, false);
