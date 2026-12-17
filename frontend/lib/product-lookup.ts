export interface ProductDetails {
  name: string;
  description: string;
}

interface ProductResponse {
  status?: number;
  product?: {
    product_name?: string;
    product_name_en?: string;
    brands?: string;
    quantity?: string;
  };
}

export async function lookupProduct(
  barcode: string,
  signal: AbortSignal,
): Promise<ProductDetails | null> {
  const url = new URL(
    `https://world.openfoodfacts.org/api/v3/product/${encodeURIComponent(barcode)}`,
  );
  url.searchParams.set("product_type", "all");
  url.searchParams.set("fields", "product_name,product_name_en,brands,quantity");

  const response = await fetch(url, { signal, cache: "no-store" });
  if (!response.ok) return null;
  const data = (await response.json()) as ProductResponse;
  const product = data.product;
  const name = product?.product_name_en?.trim() || product?.product_name?.trim() || "";
  if (data.status !== 1 || !name) return null;

  return {
    name,
    description: [product?.brands?.trim(), product?.quantity?.trim()].filter(Boolean).join(" · "),
  };
}
