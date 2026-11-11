import { QueryClient } from "@tanstack/react-query";
import { ApiError } from "./client";

/** Reads retry only what may pass by retrying; the stream keeps data fresh,
 * so nothing refetches on focus. */
export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 10_000,
      refetchOnWindowFocus: false,
      retry: (failures, error) => failures < 3 && (!(error instanceof ApiError) || error.retryable),
    },
    mutations: { retry: false },
  },
});
