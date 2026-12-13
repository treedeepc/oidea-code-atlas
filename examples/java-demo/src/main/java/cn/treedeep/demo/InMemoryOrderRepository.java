package cn.treedeep.demo;

import java.util.HashMap;
import java.util.Map;

public final class InMemoryOrderRepository implements OrderRepository {
    private final Map<String, Order> orders = new HashMap<>();

    @Override
    public Order find(String id) { return orders.get(id); }

    @Override
    public void save(Order order) { orders.put(order.id(), order); }
}
