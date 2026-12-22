package community

import (
	"context"
	"log/slog"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

// slowQuery is far above the usual duration of any statement of this service.
const slowQuery = 500 * time.Millisecond

// ConfigurePool bounds how long PostgreSQL works or waits for one statement, and
// logs the slow ones. Values already present in the connection string take precedence.
func ConfigurePool(config *pgxpool.Config) {
	params := config.ConnConfig.RuntimeParams
	for name, value := range map[string]string{
		"statement_timeout":                   "10s",
		"lock_timeout":                        "5s",
		"idle_in_transaction_session_timeout": "30s",
	} {
		if _, found := params[name]; !found {
			params[name] = value
		}
	}
	config.ConnConfig.Tracer = slowQueries{threshold: slowQuery, log: slog.Default()}
}

type slowQueries struct {
	threshold time.Duration
	log       *slog.Logger
}

type startedQuery struct {
	sql string
	at  time.Time
}

type startedQueryKey struct{}

func (slowQueries) TraceQueryStart(ctx context.Context, _ *pgx.Conn, data pgx.TraceQueryStartData) context.Context {
	return context.WithValue(ctx, startedQueryKey{}, startedQuery{data.SQL, time.Now()})
}

// TraceQueryEnd logs the statement without its arguments, which hold messages and credentials.
func (q slowQueries) TraceQueryEnd(ctx context.Context, _ *pgx.Conn, data pgx.TraceQueryEndData) {
	started, ok := ctx.Value(startedQueryKey{}).(startedQuery)
	if !ok {
		return
	}
	duration := time.Since(started.at)
	if duration < q.threshold {
		return
	}
	const maxLength = 300
	text := strings.Join(strings.Fields(started.sql), " ")
	if len(text) > maxLength {
		text = text[:maxLength] + "…"
	}
	q.log.Warn("slow database query", "duration", duration, "failed", data.Err != nil, "sql", text)
}
