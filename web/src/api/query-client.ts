import { QueryClient } from "@tanstack/react-query";
import { ApiError } from "./client";
import { MAX_AGE_MS } from "./persist";

/** Reads retry only what may pass by retrying; the stream keeps data fresh,
 * so nothing refetches on focus. */
export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 10_000,
      // Kept as long as the persisted cache is, or a restored query would be collected at once.
      gcTime: MAX_AGE_MS,
      refetchOnWindowFocus: false,
      retry: (failures, error) => failures < 3 && (!(error instanceof ApiError) || error.retryable),
    },
    mutations: { retry: false },
  },
});
