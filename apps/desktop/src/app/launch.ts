// What the engine said at launch (the network, the data folder), for every screen.

import { createContext, useContext } from "react";
import type { LaunchInfo } from "../api/generated/types";

export const LaunchContext = createContext<LaunchInfo | null>(null);
export const useLaunch = () => useContext(LaunchContext)!;
