-- Run with a temporary data directory. The demo has no persistent history.
naive.backends.register("choices", "choices")
naive.g.backend = "choices"
