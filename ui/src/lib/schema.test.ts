import { describe, expect, it } from 'vitest';
import { buildConfig, fieldsFromSchema, initialValues } from './schema';

const schema = {
  type: 'object',
  properties: {
    endpoint: { type: 'string', format: 'uri', 'x-label': { en: 'Endpoint', vi: 'Địa chỉ' }, default: 'https://api.example.com' },
    model: { type: 'string', enum: ['fast', 'accurate'], title: 'Model' },
    timeout_ms: { type: 'integer', minimum: 100 },
    temperature: { type: 'number' },
    streaming: { type: 'boolean', default: true },
    extra: { type: 'object' },
  },
  required: ['endpoint', 'model'],
};

describe('fieldsFromSchema', () => {
  it('maps JSON Schema properties to localized form controls', () => {
    const fields = fieldsFromSchema(schema);
    expect(fields.map((f) => [f.key, f.control, f.required])).toEqual([
      ['endpoint', 'url', true],
      ['model', 'select', true],
      ['timeout_ms', 'integer', false],
      ['temperature', 'number', false],
      ['streaming', 'boolean', false],
      ['extra', 'json', false],
    ]);
    expect(fields[0].label('vi')).toBe('Địa chỉ');
    expect(fields[1].label('vi')).toBe('Model');
    expect(fields[2].label('en')).toBe('timeout_ms');
  });

  it('handles schemas without properties', () => {
    expect(fieldsFromSchema({ type: 'object', additionalProperties: false })).toEqual([]);
  });
});

describe('buildConfig', () => {
  const fields = fieldsFromSchema(schema);

  it('starts from schema defaults and round-trips typed values', () => {
    const values = initialValues(fields);
    expect(values.endpoint).toBe('https://api.example.com');
    expect(values.streaming).toBe(true);
    values.model = JSON.stringify('accurate');
    values.timeout_ms = '2500';
    values.temperature = '0.2';
    values.extra = '{"a":1}';
    expect(buildConfig(fields, values)).toEqual({
      config: { endpoint: 'https://api.example.com', model: 'accurate', timeout_ms: 2500, temperature: 0.2, streaming: true, extra: { a: 1 } },
      errors: {},
    });
  });

  it('omits empty optional values and reports invalid ones', () => {
    const values = initialValues(fields, { endpoint: '', timeout_ms: 1 });
    values.timeout_ms = '1.5';
    values.temperature = 'abc';
    values.extra = '{';
    const { config, errors } = buildConfig(fields, values);
    expect(errors).toEqual({ endpoint: 'required', model: 'required', timeout_ms: 'integer', temperature: 'number', extra: 'json' });
    expect(config).toEqual({ streaming: false });
  });

  it('prefills edits from the saved profile config', () => {
    const values = initialValues(fields, { endpoint: 'http://127.0.0.1:8080', model: 'fast', extra: { b: 2 } });
    expect(values.model).toBe('"fast"');
    expect(JSON.parse(values.extra as string)).toEqual({ b: 2 });
    expect(values.timeout_ms).toBe('');
  });
});
