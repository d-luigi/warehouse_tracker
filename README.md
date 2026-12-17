# Warehouse Tracker

Rust API (`backend/`) + PostgreSQL on Render, Next.js frontend (`frontend/`).

## Deploy
1. Push this repo to GitHub (`schema.sql` lives in `backend/internal/store/` and is applied automatically on startup).
2. Render → New → Blueprint → select the repo. It creates `warehouse-db` and `warehouse-tracker-api`.
3. In the API service's Environment tab, set `CORS_ORIGIN` to your frontend URL (e.g. `https://your-app.vercel.app`).
4. Deploy the frontend (e.g. Vercel, root directory `frontend`) with `NEXT_PUBLIC_API_URL` = your Render API URL.

## Local development
In PowerShell, start the local database and API:

    .\local-db.ps1 start
    Set-Location backend
    cargo run

The local database listens on `127.0.0.1:5433`. The API creates its tables at startup.
Set `DATABASE_URL` if you want to use a different PostgreSQL database.

In a second terminal, start the frontend:

    Set-Location frontend
    npm install
    npm run dev
