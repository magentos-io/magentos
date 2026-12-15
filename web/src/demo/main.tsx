/**
 * Entry of the demo build (`vite build --mode demo`): the console as it is,
 * calling a fake API that lives in the page. No backend, no network.
 */
import "@/app/globals.css";
import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider } from "@tanstack/react-router";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { Toaster } from "sonner";
import { queryClient } from "@/api/query-client";
import { setToken } from "@/api/session";
import { router } from "@/app/router";
import { installMockApi } from "./mock-api";

installMockApi();
setToken("demo");

const root = document.getElementById("root");
if (!root) throw new Error("demo.html has no #root");

createRoot(root).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
      <Toaster theme="dark" position="bottom-right" />
    </QueryClientProvider>
  </StrictMode>,
);
