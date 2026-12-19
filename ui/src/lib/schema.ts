import type { Label, Locale } from './ipc';

export type FieldControl = 'text' | 'url' | 'number' | 'integer' | 'boolean' | 'select' | 'json';
export type FieldValue = string | number | boolean | null;
export type FieldError = 'required' | 'number' | 'integer' | 'json';

export interface ConfigField {
  key: string;
  control: FieldControl;
  required: boolean;
  label: (locale: Locale) => string;
  description: (locale: Locale) => string | null;
  options: { value: string; raw: unknown }[];
  defaultValue: unknown;
  min?: number;
  max?: number;
  maxLength?: number;
}

type Schema = Record<string, unknown>;

function localized(schema: Schema, key: 'label' | 'description', fallback: unknown) {
  const custom = schema[`x-${key}`] as Partial<Label> | undefined;
  return (locale: Locale): string | null => {
    if (custom && typeof custom === 'object') {
      const text = custom[locale] ?? custom.en ?? custom.vi;
      if (typeof text === 'string') return text;
    }
    return typeof fallback === 'string' ? fallback : null;
  };
}

function controlFor(schema: Schema): FieldControl {
  if (Array.isArray(schema.enum)) return 'select';
  switch (schema.type) {
    case 'string':
      return schema.format === 'uri' || schema.format === 'uri-reference' ? 'url' : 'text';
    case 'number':
      return 'number';
    case 'integer':
      return 'integer';
    case 'boolean':
      return 'boolean';
    default:
      return 'json';
  }
}

export function fieldsFromSchema(schema: Schema): ConfigField[] {
  const properties = (schema.properties ?? {}) as Record<string, Schema>;
  const required = new Set(Array.isArray(schema.required) ? (schema.required as string[]) : []);
  return Object.entries(properties).map(([key, prop]) => {
    const label = localized(prop, 'label', prop.title);
    return {
      key,
      control: controlFor(prop),
      required: required.has(key),
      label: (locale) => label(locale) ?? key,
      description: localized(prop, 'description', prop.description),
      options: Array.isArray(prop.enum)
        ? prop.enum.map((raw) => ({ value: JSON.stringify(raw), raw }))
        : [],
      defaultValue: prop.default,
      min: typeof prop.minimum === 'number' ? prop.minimum : undefined,
      max: typeof prop.maximum === 'number' ? prop.maximum : undefined,
      maxLength: typeof prop.maxLength === 'number' ? prop.maxLength : undefined,
    };
  });
}

function toFieldValue(field: ConfigField, value: unknown): FieldValue {
  if (field.control === 'boolean') return value === true;
  if (value === undefined || value === null) return '';
  if (field.control === 'select') return JSON.stringify(value);
  if (field.control === 'json') return JSON.stringify(value, null, 2);
  return String(value);
}

export function initialValues(
  fields: ConfigField[],
  config?: Record<string, unknown>,
): Record<string, FieldValue> {
  return Object.fromEntries(
    fields.map((f) => [f.key, toFieldValue(f, config ? config[f.key] : f.defaultValue)]),
  );
}

export function buildConfig(
  fields: ConfigField[],
  values: Record<string, FieldValue>,
): { config: Record<string, unknown>; errors: Record<string, FieldError> } {
  const config: Record<string, unknown> = {};
  const errors: Record<string, FieldError> = {};
  for (const field of fields) {
    const value = values[field.key];
    if (field.control === 'boolean') {
      config[field.key] = value === true;
      continue;
    }
    const text = value === null || value === undefined ? '' : String(value).trim();
    if (text === '') {
      if (field.required) errors[field.key] = 'required';
      continue;
    }
    switch (field.control) {
      case 'number':
      case 'integer': {
        const n = Number(text);
        if (!Number.isFinite(n)) errors[field.key] = 'number';
        else if (field.control === 'integer' && !Number.isInteger(n)) errors[field.key] = 'integer';
        else config[field.key] = n;
        break;
      }
      case 'select':
        config[field.key] = field.options.find((o) => o.value === text)?.raw;
        break;
      case 'json':
        try {
          config[field.key] = JSON.parse(text);
        } catch {
          errors[field.key] = 'json';
        }
        break;
      default:
        config[field.key] = text;
    }
  }
  return { config, errors };
}
